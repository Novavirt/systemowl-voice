//! Shared application state.

use crate::config::Config;
use crate::mail::Mailer;
use crate::ratelimit::RateLimiter;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use systemowl_database::Db;
use systemowl_database::crypto::SecretBox;
use systemowl_domain::ai::AiProvider;
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub cfg: Arc<Config>,
    pub secrets: Arc<SecretBox>,
    pub mailer: Arc<dyn Mailer>,
    pub limiter: Arc<RateLimiter>,
    /// Override for tests: use this AI provider for every call.
    pub ai_override: Option<Arc<dyn AiProvider>>,
    /// Live calls (for observability and graceful shutdown).
    pub live_calls: Arc<Mutex<HashMap<Uuid, chrono::DateTime<chrono::Utc>>>>,
    pub started_at: chrono::DateTime<chrono::Utc>,
}

impl AppState {
    pub fn new(db: Db, cfg: Config, mailer: Arc<dyn Mailer>) -> anyhow::Result<Self> {
        let keys: Vec<(i32, &str)> = cfg.master_keys.iter().map(|(v, k)| (*v, k.as_str())).collect();
        let secrets = SecretBox::new(&keys, cfg.master_key_version).map_err(|e| anyhow::anyhow!("master keys: {e}"))?;
        let limiter = RateLimiter::new(cfg.redis_url.as_deref());
        Ok(Self {
            db,
            cfg: Arc::new(cfg),
            secrets: Arc::new(secrets),
            mailer,
            limiter: Arc::new(limiter),
            ai_override: None,
            live_calls: Arc::new(Mutex::new(HashMap::new())),
            started_at: chrono::Utc::now(),
        })
    }
}
