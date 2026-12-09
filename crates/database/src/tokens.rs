//! Random tokens and hashing helpers. Only token hashes are stored.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{Rng, RngCore};
use sha2::{Digest, Sha256};

/// 256-bit URL-safe random token.
pub fn random_token() -> String {
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

/// Numeric one-time code of `len` digits (uniform, no modulo bias).
pub fn numeric_code(len: usize) -> String {
    let mut rng = rand::rngs::OsRng;
    (0..len).map(|_| char::from(b'0' + rng.gen_range(0..10u8))).collect()
}

/// SHA-256 hex digest of a high-entropy token (sessions, invitations).
pub fn hash_token(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// Salted hash for low-entropy codes, bound to a challenge ID. Brute force is
/// prevented by attempt limits and expiry, not by hash cost.
pub fn hash_code(challenge_id: &uuid::Uuid, code: &str, pepper: &str) -> String {
    let mut h = Sha256::new();
    h.update(pepper.as_bytes());
    h.update(b"|");
    h.update(challenge_id.as_bytes());
    h.update(b"|");
    h.update(code.as_bytes());
    hex(&h.finalize())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 43);
        let c = numeric_code(6);
        assert_eq!(c.len(), 6);
        assert!(c.chars().all(|c| c.is_ascii_digit()));
        let id = uuid::Uuid::now_v7();
        assert_eq!(hash_code(&id, "123456", "p"), hash_code(&id, "123456", "p"));
        assert_ne!(hash_code(&id, "123456", "p"), hash_code(&uuid::Uuid::now_v7(), "123456", "p"));
    }
}
