//! Authenticated encryption (AES-256-GCM) for integration credentials.
//!
//! The associated data binds each ciphertext to its organization, record ID,
//! and purpose, so a ciphertext copied to another tenant or row fails to
//! decrypt. Keys are versioned to support rotation.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::{Engine, engine::general_purpose::STANDARD};
use rand::RngCore;
use std::collections::HashMap;
use systemowl_domain::{OrgId, Secret};
use uuid::Uuid;

#[derive(Clone)]
pub struct SecretBox {
    keys: HashMap<i32, Aes256Gcm>,
    current: i32,
}

impl std::fmt::Debug for SecretBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretBox(current_version={})", self.current)
    }
}

pub struct Sealed {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub key_version: i32,
}

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("master key must be 32 bytes, base64 encoded")]
    BadKey,
    #[error("unknown key version {0}")]
    UnknownVersion(i32),
    #[error("decryption failed")]
    Decrypt,
    #[error("encryption failed")]
    Encrypt,
}

impl SecretBox {
    /// `keys` maps version → base64 32-byte key. `current` is used for new encryptions.
    pub fn new(keys: &[(i32, &str)], current: i32) -> Result<Self, CryptoError> {
        let mut map = HashMap::new();
        for (v, k) in keys {
            let raw = STANDARD.decode(k.trim()).map_err(|_| CryptoError::BadKey)?;
            if raw.len() != 32 {
                return Err(CryptoError::BadKey);
            }
            map.insert(*v, Aes256Gcm::new_from_slice(&raw).map_err(|_| CryptoError::BadKey)?);
        }
        if !map.contains_key(&current) {
            return Err(CryptoError::UnknownVersion(current));
        }
        Ok(Self { keys: map, current })
    }

    pub fn generate_key() -> String {
        let mut k = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut k);
        STANDARD.encode(k)
    }

    fn aad(org: OrgId, id: Uuid, purpose: &str) -> Vec<u8> {
        format!("systemowl:v1:{}:{}:{}", org.0, id, purpose).into_bytes()
    }

    pub fn seal(&self, org: OrgId, id: Uuid, purpose: &str, plaintext: &str) -> Result<Sealed, CryptoError> {
        let cipher = &self.keys[&self.current];
        let mut nonce = [0u8; 12];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let aad = Self::aad(org, id, purpose);
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: plaintext.as_bytes(), aad: &aad })
            .map_err(|_| CryptoError::Encrypt)?;
        Ok(Sealed { ciphertext, nonce: nonce.to_vec(), key_version: self.current })
    }

    pub fn open(&self, org: OrgId, id: Uuid, purpose: &str, sealed: &Sealed) -> Result<Secret<String>, CryptoError> {
        let cipher = self.keys.get(&sealed.key_version).ok_or(CryptoError::UnknownVersion(sealed.key_version))?;
        if sealed.nonce.len() != 12 {
            return Err(CryptoError::Decrypt);
        }
        let aad = Self::aad(org, id, purpose);
        let pt = cipher
            .decrypt(Nonce::from_slice(&sealed.nonce), Payload { msg: &sealed.ciphertext, aad: &aad })
            .map_err(|_| CryptoError::Decrypt)?;
        String::from_utf8(pt).map(Secret::new).map_err(|_| CryptoError::Decrypt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_binding() {
        let k = SecretBox::generate_key();
        let b = SecretBox::new(&[(1, &k)], 1).unwrap();
        let org = OrgId::new();
        let id = Uuid::now_v7();
        let s = b.seal(org, id, "anthropic_api_key", "sk-ant-xyz").unwrap();
        assert_eq!(b.open(org, id, "anthropic_api_key", &s).unwrap().expose(), "sk-ant-xyz");
        // Bound to org, id, and purpose.
        assert!(b.open(OrgId::new(), id, "anthropic_api_key", &s).is_err());
        assert!(b.open(org, Uuid::now_v7(), "anthropic_api_key", &s).is_err());
        assert!(b.open(org, id, "twilio_auth_token", &s).is_err());
    }

    #[test]
    fn rotation() {
        let k1 = SecretBox::generate_key();
        let k2 = SecretBox::generate_key();
        let old = SecretBox::new(&[(1, &k1)], 1).unwrap();
        let org = OrgId::new();
        let id = Uuid::now_v7();
        let s = old.seal(org, id, "p", "secret").unwrap();
        let new = SecretBox::new(&[(1, &k1), (2, &k2)], 2).unwrap();
        assert_eq!(new.open(org, id, "p", &s).unwrap().expose(), "secret");
        assert_eq!(new.seal(org, id, "p", "x").unwrap().key_version, 2);
    }

    #[test]
    fn rejects_bad_keys() {
        assert!(SecretBox::new(&[(1, "short")], 1).is_err());
        assert!(SecretBox::new(&[(1, &SecretBox::generate_key())], 2).is_err());
    }
}
