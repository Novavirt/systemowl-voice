//! Environment-based configuration. See `.env.example` and `docs/configuration.md`.

use anyhow::{Context, Result, bail};
use std::net::SocketAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Development,
    Production,
}

#[derive(Clone)]
pub struct Config {
    pub environment: Environment,
    pub bind_addr: SocketAddr,
    /// Public HTTPS base URL Twilio uses to reach us, e.g. `https://voice.example.com`.
    /// Used for TwiML URLs and for canonical signature validation.
    pub public_base_url: String,
    pub database_url: String,
    pub database_max_connections: u32,
    pub run_migrations: bool,
    /// Versioned master keys for credential encryption: `(version, base64 key)`.
    pub master_keys: Vec<(i32, String)>,
    pub master_key_version: i32,
    /// Secret pepper mixed into verification-code hashes.
    pub verification_pepper: String,
    pub anthropic_api_key: Option<String>,
    pub anthropic_base_url: String,
    pub default_ai_model: String,
    /// Platform-level Twilio auth token for numbers without an org-specific config.
    pub twilio_auth_token: Option<String>,
    /// Signature validation can only be disabled in development.
    pub twilio_validate_signatures: bool,
    pub smtp_url: Option<String>,
    pub email_from: String,
    pub web_dist_dir: Option<String>,
    pub redis_url: Option<String>,
    pub allow_registration: bool,
    pub cookie_secure: bool,
    pub log_json: bool,
    pub session_ttl_hours: i64,
    /// Trust `X-Forwarded-For` for client IPs (only behind a trusted reverse proxy).
    pub trust_proxy: bool,
    /// Seed the synthetic demonstration tenant on startup.
    pub demo_seed: bool,
    /// Twilio number (E.164) to attach to the demo tenant when seeding.
    pub demo_phone_number: Option<String>,
    /// Hosts that organizations may configure as custom provider endpoints.
    /// Empty (the default) disables custom endpoints entirely.
    pub outbound_endpoint_allowlist: Vec<String>,
    /// Platform-wide limits across all organizations (hosted demo protection).
    /// `None` = no platform-wide limit.
    pub platform_limits: PlatformLimits,
}

#[derive(Debug, Clone, Default)]
pub struct PlatformLimits {
    pub max_concurrent_calls: Option<i64>,
    pub daily_ai_tokens: Option<f64>,
    pub daily_spend_usd: Option<f64>,
}

impl PlatformLimits {
    pub fn any(&self) -> bool {
        self.max_concurrent_calls.is_some() || self.daily_ai_tokens.is_some() || self.daily_spend_usd.is_some()
    }
    /// Whether the given platform totals allow more AI work (and, when
    /// `admitting`, another call).
    pub fn allows(&self, active_calls: i64, tokens_today: f64, spend_today: f64, admitting: bool) -> bool {
        !(admitting && self.max_concurrent_calls.is_some_and(|m| active_calls >= m)
            || self.daily_ai_tokens.is_some_and(|m| tokens_today >= m)
            || self.daily_spend_usd.is_some_and(|m| spend_today >= m))
    }
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("environment", &self.environment)
            .field("bind_addr", &self.bind_addr)
            .field("public_base_url", &self.public_base_url)
            .field("anthropic_configured", &self.anthropic_api_key.is_some())
            .field("twilio_platform_token_configured", &self.twilio_auth_token.is_some())
            .field("twilio_validate_signatures", &self.twilio_validate_signatures)
            .field("smtp_configured", &self.smtp_url.is_some())
            .finish_non_exhaustive()
    }
}

fn var(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn flag(k: &str, default: bool) -> bool {
    var(k).map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")).unwrap_or(default)
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let environment = match var("SYSTEMOWL_ENV").as_deref() {
            Some("production") | Some("prod") => Environment::Production,
            _ => Environment::Development,
        };
        let prod = environment == Environment::Production;

        let public_base_url = var("PUBLIC_BASE_URL").unwrap_or_else(|| "http://localhost:8080".into());
        let public_base_url = public_base_url.trim_end_matches('/').to_string();
        let parsed = url::Url::parse(&public_base_url).context("PUBLIC_BASE_URL must be a valid URL")?;
        if prod && parsed.scheme() != "https" {
            bail!("PUBLIC_BASE_URL must use https in production");
        }

        let master_keys: Vec<(i32, String)> = match var("SYSTEMOWL_MASTER_KEYS") {
            Some(s) => s
                .split(',')
                .map(|kv| {
                    let (v, k) = kv.split_once(':').context("SYSTEMOWL_MASTER_KEYS entries must be version:base64key")?;
                    Ok((v.trim().parse::<i32>().context("key version must be an integer")?, k.trim().to_string()))
                })
                .collect::<Result<_>>()?,
            None if prod => bail!("SYSTEMOWL_MASTER_KEYS is required in production"),
            None => {
                tracing::warn!("SYSTEMOWL_MASTER_KEYS not set; using an insecure development key");
                vec![(1, "ZGV2LW9ubHktaW5zZWN1cmUta2V5LTMyLWJ5dGVzISE=".into())]
            }
        };
        let master_key_version = var("SYSTEMOWL_MASTER_KEY_VERSION")
            .map(|v| v.parse())
            .transpose()
            .context("SYSTEMOWL_MASTER_KEY_VERSION")?
            .unwrap_or_else(|| master_keys.iter().map(|k| k.0).max().unwrap_or(1));

        let verification_pepper = match var("SYSTEMOWL_VERIFICATION_PEPPER") {
            Some(p) if p.len() >= 16 => p,
            Some(_) => bail!("SYSTEMOWL_VERIFICATION_PEPPER must be at least 16 characters"),
            None if prod => bail!("SYSTEMOWL_VERIFICATION_PEPPER is required in production"),
            None => "development-only-pepper-change-me".into(),
        };

        let twilio_validate_signatures = flag("TWILIO_VALIDATE_SIGNATURES", true);
        if prod && !twilio_validate_signatures {
            bail!("TWILIO_VALIDATE_SIGNATURES cannot be disabled in production");
        }

        Ok(Self {
            environment,
            bind_addr: var("BIND_ADDR").unwrap_or_else(|| "0.0.0.0:8080".into()).parse().context("BIND_ADDR")?,
            public_base_url,
            database_url: var("DATABASE_URL").context("DATABASE_URL is required")?,
            database_max_connections: var("DATABASE_MAX_CONNECTIONS").and_then(|v| v.parse().ok()).unwrap_or(20),
            run_migrations: flag("RUN_MIGRATIONS", true),
            master_keys,
            master_key_version,
            verification_pepper,
            anthropic_api_key: var("ANTHROPIC_API_KEY"),
            anthropic_base_url: var("ANTHROPIC_BASE_URL").unwrap_or_else(|| systemowl_ai_anthropic::DEFAULT_BASE_URL.into()),
            default_ai_model: var("DEFAULT_AI_MODEL").unwrap_or_else(|| systemowl_ai_anthropic::DEFAULT_MODEL.into()),
            twilio_auth_token: var("TWILIO_AUTH_TOKEN"),
            twilio_validate_signatures,
            smtp_url: var("SMTP_URL"),
            email_from: var("EMAIL_FROM").unwrap_or_else(|| "SystemOwl Voice <no-reply@localhost>".into()),
            web_dist_dir: var("WEB_DIST_DIR"),
            redis_url: var("REDIS_URL"),
            allow_registration: flag("ALLOW_REGISTRATION", true),
            cookie_secure: flag("COOKIE_SECURE", prod || parsed.scheme() == "https"),
            log_json: flag("LOG_JSON", prod),
            session_ttl_hours: var("SESSION_TTL_HOURS").and_then(|v| v.parse().ok()).unwrap_or(24 * 7),
            trust_proxy: flag("TRUST_PROXY", false),
            demo_seed: flag("DEMO_SEED", false),
            demo_phone_number: var("DEMO_PHONE_NUMBER"),
            outbound_endpoint_allowlist: var("OUTBOUND_ENDPOINT_ALLOWLIST")
                .map(|v| v.split(',').map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty()).collect())
                .unwrap_or_default(),
            platform_limits: PlatformLimits {
                max_concurrent_calls: var("PLATFORM_MAX_CONCURRENT_CALLS")
                    .map(|v| v.parse())
                    .transpose()
                    .context("PLATFORM_MAX_CONCURRENT_CALLS")?,
                daily_ai_tokens: var("PLATFORM_DAILY_AI_TOKENS").map(|v| v.parse()).transpose().context("PLATFORM_DAILY_AI_TOKENS")?,
                daily_spend_usd: var("PLATFORM_DAILY_SPEND_USD").map(|v| v.parse()).transpose().context("PLATFORM_DAILY_SPEND_USD")?,
            },
        })
    }

    pub fn is_production(&self) -> bool {
        self.environment == Environment::Production
    }

    /// Public WebSocket base (`wss://…` for `https://…`).
    pub fn public_ws_base(&self) -> String {
        if let Some(rest) = self.public_base_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.public_base_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            self.public_base_url.clone()
        }
    }

    /// Minimal config for tests.
    pub fn for_tests(database_url: &str) -> Self {
        Self {
            environment: Environment::Development,
            bind_addr: "127.0.0.1:0".parse().expect("valid"),
            public_base_url: "https://voice.test.example".into(),
            database_url: database_url.into(),
            database_max_connections: 5,
            run_migrations: true,
            master_keys: vec![(1, "ZGV2LW9ubHktaW5zZWN1cmUta2V5LTMyLWJ5dGVzISE=".into())],
            master_key_version: 1,
            verification_pepper: "test-pepper-0123456789".into(),
            anthropic_api_key: None,
            anthropic_base_url: systemowl_ai_anthropic::DEFAULT_BASE_URL.into(),
            default_ai_model: "mock".into(),
            twilio_auth_token: Some("test_auth_token".into()),
            twilio_validate_signatures: true,
            smtp_url: None,
            email_from: "test@localhost".into(),
            web_dist_dir: None,
            redis_url: None,
            allow_registration: true,
            cookie_secure: false,
            log_json: false,
            session_ttl_hours: 24,
            trust_proxy: false,
            demo_seed: false,
            demo_phone_number: None,
            outbound_endpoint_allowlist: vec![],
            platform_limits: PlatformLimits::default(),
        }
    }
}
