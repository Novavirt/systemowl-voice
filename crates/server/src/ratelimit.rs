//! Fixed-window rate limiting.
//!
//! v0.1.0 uses an in-process limiter (correct for a single-instance VPS
//! deployment). `REDIS_URL` is accepted for forward compatibility; a shared
//! Redis-backed limiter is planned for multi-instance deployments.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct RateLimiter {
    windows: Mutex<HashMap<String, (Instant, u32)>>,
}

impl RateLimiter {
    pub fn new(redis_url: Option<&str>) -> Self {
        if redis_url.is_some() {
            tracing::info!("REDIS_URL is set; v0.1.0 still uses the in-process rate limiter (single instance)");
        }
        Self { windows: Mutex::new(HashMap::new()) }
    }

    /// Returns `true` if the action identified by `key` is allowed.
    pub fn check(&self, key: &str, limit: u32, window: Duration) -> bool {
        let now = Instant::now();
        let Ok(mut map) = self.windows.lock() else { return false };
        if map.len() > 100_000 {
            map.retain(|_, (start, _)| now.duration_since(*start) < Duration::from_secs(3600));
        }
        let entry = map.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        if entry.1 >= limit {
            return false;
        }
        entry.1 += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits() {
        let r = RateLimiter::new(None);
        for _ in 0..3 {
            assert!(r.check("a", 3, Duration::from_secs(60)));
        }
        assert!(!r.check("a", 3, Duration::from_secs(60)));
        assert!(r.check("b", 3, Duration::from_secs(60)));
        assert!(r.check("c", 1, Duration::from_millis(1)));
        std::thread::sleep(Duration::from_millis(5));
        assert!(r.check("c", 1, Duration::from_millis(1)));
    }
}
