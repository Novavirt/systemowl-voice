//! `systemowl-voice` binary.
//!
//! Commands:
//!   serve (default)          Run the server
//!   migrate                  Apply database migrations and exit
//!   seed-demo                Create the synthetic demonstration tenant
//!   create-user EMAIL NAME [--platform-admin] [--demo-member]
//!                            Create a user; password read from SYSTEMOWL_NEW_PASSWORD
//!   add-demo-contact PHONE EMAIL FIRST LAST
//!                            Register a judge/tester in the synthetic demo tenant
//!   gen-key                  Print a new base64 master encryption key
//!   retention                Run the retention job once

use anyhow::{Context, Result, bail};
use std::sync::Arc;
use systemowl_database::Db;
use systemowl_database::repo::{auth as auth_repo, orgs};
use systemowl_server::config::Config;
use systemowl_server::mail::{LogMailer, Mailer, SmtpMailer};
use systemowl_server::state::AppState;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("serve");
    if cmd == "gen-key" {
        println!("{}", systemowl_database::crypto::SecretBox::generate_key());
        return Ok(());
    }
    if matches!(cmd, "help" | "--help" | "-h") {
        println!(
            "usage: systemowl-voice [serve|migrate|seed-demo|create-user EMAIL NAME [--platform-admin] [--demo-member]|add-demo-contact PHONE EMAIL FIRST LAST|gen-key|retention]"
        );
        return Ok(());
    }

    let cfg = Config::from_env()?;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,tower_http=info"));
    if cfg.log_json {
        tracing_subscriber::fmt().with_env_filter(filter).json().init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    let db = Db::connect(&cfg.database_url, cfg.database_max_connections).await.context("connecting to database")?;
    if cfg.run_migrations || cmd == "migrate" {
        db.migrate().await.context("running migrations")?;
        let mut tx = db.global_tx().await?;
        auth_repo::sync_role_permissions(&mut tx).await?;
        tx.commit().await?;
    }
    if cmd == "migrate" {
        tracing::info!("migrations applied");
        return Ok(());
    }

    let safety = db.role_safety().await?;
    if !safety.rls_effective() {
        if cfg.is_production() {
            bail!("the database role is a superuser or has BYPASSRLS; row-level security would not apply. Use a least-privileged role.");
        }
        tracing::warn!("database role bypasses row-level security; tenant isolation relies on application checks only (development)");
    }

    let mailer: Arc<dyn Mailer> = match &cfg.smtp_url {
        Some(url) => Arc::new(SmtpMailer::new(url, &cfg.email_from)?),
        None => {
            if cfg.is_production() {
                tracing::warn!("SMTP_URL is not set: verification codes and account emails cannot be delivered");
            }
            Arc::new(LogMailer)
        }
    };
    let state = AppState::new(db.clone(), cfg.clone(), mailer)?;

    match cmd {
        "seed-demo" => {
            let id = systemowl_server::demo::seed(&state).await?;
            println!("demo organization: {id}");
            Ok(())
        }
        "create-user" => create_user(&state, &args[1..]).await,
        "add-demo-contact" => {
            let a = |i: usize| args.get(i).cloned().ok_or_else(|| anyhow::anyhow!("usage: add-demo-contact PHONE EMAIL FIRST LAST"));
            let id = systemowl_server::demo::add_demo_contact(&state, &a(1)?, &a(2)?, &a(3)?, &a(4)?).await?;
            println!("demo contact created: {id}");
            Ok(())
        }
        "retention" => {
            let mut tx = db.system_tx("retention (cli)").await?;
            let r = systemowl_database::repo::usage::apply_retention(&mut tx).await?;
            tx.commit().await?;
            println!("{}", serde_json::to_string_pretty(&r)?);
            Ok(())
        }
        "serve" => serve(state).await,
        other => bail!("unknown command '{other}' (try --help)"),
    }
}

async fn create_user(state: &AppState, args: &[String]) -> Result<()> {
    let email = args.first().context("EMAIL required")?;
    let name = args.get(1).context("NAME required")?;
    let password = std::env::var("SYSTEMOWL_NEW_PASSWORD").context("set SYSTEMOWL_NEW_PASSWORD")?;
    systemowl_server::auth::password::validate(&password, email).map_err(anyhow::Error::msg)?;
    let hash = systemowl_server::auth::password::hash(&password).map_err(anyhow::Error::msg)?;
    let mut tx = state.db.global_tx().await?;
    let user = match auth_repo::user_by_email(&mut tx, email).await? {
        Some(u) => {
            auth_repo::set_password(&mut tx, u.id, &hash).await?;
            u
        }
        None => auth_repo::create_user(&mut tx, email, name, &hash).await?,
    };
    auth_repo::mark_email_verified(&mut tx, user.id).await?;
    if args.iter().any(|a| a == "--platform-admin") {
        auth_repo::set_platform_admin(&mut tx, user.id, true).await?;
    }
    tx.commit().await?;
    if args.iter().any(|a| a == "--demo-member") {
        let org = systemowl_server::demo::seed(state).await?;
        let mut tx = state.db.global_tx().await?;
        orgs::add_member(&mut tx, org, user.id, "organization_owner").await?;
        tx.commit().await?;
        println!("added to demo organization {org} as owner");
    }
    println!("user ready: {}", user.id);
    Ok(())
}

async fn serve(state: AppState) -> Result<()> {
    tracing::info!(config = ?state.cfg, "starting SystemOwl Voice {}", env!("CARGO_PKG_VERSION"));
    if state.cfg.demo_seed {
        systemowl_server::demo::seed(&state).await?;
    }
    systemowl_server::spawn_retention_job(state.clone());
    let addr = state.cfg.bind_addr;
    let app = systemowl_server::router(state);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "listening");
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(async {
            let ctrl_c = tokio::signal::ctrl_c();
            #[cfg(unix)]
            let term = async {
                if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                    s.recv().await;
                }
            };
            #[cfg(not(unix))]
            let term = std::future::pending::<()>();
            tokio::select! { _ = ctrl_c => {}, _ = term => {} }
            tracing::info!("shutting down");
        })
        .await?;
    Ok(())
}
