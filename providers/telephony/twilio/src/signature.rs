//! Twilio request signature validation (`X-Twilio-Signature`).
//!
//! Algorithm (Twilio webhook security docs): take the full URL Twilio
//! requested, append each POST parameter name and value sorted by name, sign
//! with HMAC-SHA1 keyed by the account Auth Token, and compare the base64
//! digest. ConversationRelay signs the WebSocket handshake the same way, with
//! no POST parameters.
//!
//! **Canonical URL:** behind TLS terminators and reverse proxies the URL seen
//! by the application differs from the URL Twilio requested. Callers must pass
//! the *public* URL, built from configured `PUBLIC_BASE_URL` and never from
//! `Host`/`X-Forwarded-*` headers, which an attacker controls.
//!
//! Twilio's helper libraries also try the URL with and without an explicit
//! default port. We do the same.

use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use subtle::ConstantTimeEq;

type HmacSha1 = Hmac<Sha1>;

fn compute(auth_token: &str, url: &str, params: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = params.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut data = String::from(url);
    for (k, v) in sorted {
        data.push_str(k);
        data.push_str(v);
    }
    let mut mac = HmacSha1::new_from_slice(auth_token.as_bytes()).expect("HMAC accepts any key length");
    mac.update(data.as_bytes());
    STANDARD.encode(mac.finalize().into_bytes())
}

/// URL variants Twilio may have signed (with/without explicit default port).
fn url_variants(url: &str) -> Vec<String> {
    let mut out = vec![url.to_string()];
    let Ok(u) = url::Url::parse(url) else { return out };
    let Some(host) = u.host_str() else { return out };
    let default_port = match u.scheme() {
        "https" | "wss" => 443,
        "http" | "ws" => 80,
        _ => return out,
    };
    // `Url` drops explicit default ports, so `u.port()` is None for both forms.
    if u.port().is_some() {
        return out;
    }
    let mut rest = u.path().to_string();
    if let Some(q) = u.query() {
        rest.push('?');
        rest.push_str(q);
    }
    let without = format!("{}://{}{}", u.scheme(), host, rest);
    let with = format!("{}://{}:{}{}", u.scheme(), host, default_port, rest);
    for v in [without, with] {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

/// Validate a signature for `url` and form `params` (empty for GET / WebSocket).
pub fn validate_signature(auth_token: &str, url: &str, params: &[(String, String)], signature: &str) -> bool {
    if auth_token.is_empty() || signature.is_empty() {
        return false;
    }
    url_variants(url).iter().any(|u| compute(auth_token, u, params).as_bytes().ct_eq(signature.as_bytes()).into())
}

/// Compute a signature (used by the mock telephony client and tests).
pub fn sign(auth_token: &str, url: &str, params: &[(String, String)]) -> String {
    compute(auth_token, url, params)
}

/// Validator bound to an auth token.
#[derive(Clone)]
pub struct SignatureValidator {
    auth_token: String,
}

impl std::fmt::Debug for SignatureValidator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignatureValidator([REDACTED])")
    }
}

impl SignatureValidator {
    pub fn new(auth_token: impl Into<String>) -> Self {
        Self { auth_token: auth_token.into() }
    }
    pub fn validate(&self, url: &str, params: &[(String, String)], signature: &str) -> bool {
        validate_signature(&self.auth_token, url, params, signature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test vector from Twilio's webhook security documentation.
    const TOKEN: &str = "12345";
    const URL: &str = "https://mycompany.com/myapp.php?foo=1&bar=2";

    fn params() -> Vec<(String, String)> {
        [("CallSid", "CA1234567890ABCDE"), ("Caller", "+12349013030"), ("Digits", "1234"), ("From", "+12349013030"), ("To", "+18005551212")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn matches_documented_vector() {
        let sig = compute(TOKEN, URL, &params());
        assert_eq!(sig, "0/KCTR6DLpKmkAf8muzZqo1nDgQ=");
        assert!(validate_signature(TOKEN, URL, &params(), &sig));
    }

    #[test]
    fn rejects_tampering() {
        let sig = compute(TOKEN, URL, &params());
        let mut p = params();
        p[2].1 = "9999".into();
        assert!(!validate_signature(TOKEN, URL, &p, &sig));
        assert!(!validate_signature(TOKEN, "https://evil.example/myapp.php?foo=1&bar=2", &params(), &sig));
        assert!(!validate_signature("other", URL, &params(), &sig));
        assert!(!validate_signature(TOKEN, URL, &params(), ""));
        assert!(!validate_signature("", URL, &params(), &sig));
    }

    #[test]
    fn websocket_url_without_params() {
        let ws = "wss://voice.example.com/twilio/relay?session=abc";
        let sig = sign(TOKEN, ws, &[]);
        assert!(validate_signature(TOKEN, ws, &[], &sig));
    }

    #[test]
    fn accepts_signature_computed_with_explicit_port() {
        let with_port = "https://voice.example.com:443/twilio/voice";
        let sig = sign(TOKEN, with_port, &[]);
        assert!(validate_signature(TOKEN, "https://voice.example.com/twilio/voice", &[], &sig));
        let sig2 = sign(TOKEN, "https://voice.example.com/twilio/voice", &[]);
        assert!(validate_signature(TOKEN, with_port, &[], &sig2));
    }
}
