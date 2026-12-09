//! Argon2id password hashing (OWASP-recommended parameters via argon2 defaults:
//! m=19 MiB, t=2, p=1).

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng};
use argon2::{Algorithm, Argon2, Params, Version};

fn hasher() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::default())
}

pub fn hash(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    hasher().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| e.to_string())
}

pub fn verify(password: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => hasher().verify_password(password.as_bytes(), &parsed).is_ok(),
        Err(_) => false,
    }
}

/// A fixed hash used to equalize timing when the user does not exist.
pub fn dummy_verify(password: &str) {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let h = DUMMY.get_or_init(|| hash("dummy-password-for-timing").unwrap_or_default());
    let _ = verify(password, h);
}

/// Basic password policy: length, not trivially common.
pub fn validate(password: &str, email: &str) -> Result<(), String> {
    if password.chars().count() < 12 {
        return Err("Password must be at least 12 characters.".into());
    }
    if password.len() > 1024 {
        return Err("Password is too long.".into());
    }
    let lower = password.to_lowercase();
    let local = email.split('@').next().unwrap_or_default().to_lowercase();
    if !local.is_empty() && local.len() >= 4 && lower.contains(&local) {
        return Err("Password must not contain your email address.".into());
    }
    const COMMON: &[&str] = &["password1234", "123456789012", "qwertyuiopas", "passwordpassword", "letmein12345"];
    if COMMON.contains(&lower.as_str()) {
        return Err("Password is too common.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hash_and_verify() {
        let h = hash("correct horse battery staple").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify("correct horse battery staple", &h));
        assert!(!verify("wrong", &h));
        assert!(!verify("x", "not-a-hash"));
    }
    #[test]
    fn policy() {
        assert!(validate("short", "a@b.c").is_err());
        assert!(validate("password1234", "a@b.c").is_err());
        assert!(validate("janedoe-is-great", "janedoe@x.com").is_err());
        assert!(validate("a perfectly fine passphrase", "jane@x.com").is_ok());
    }
}
