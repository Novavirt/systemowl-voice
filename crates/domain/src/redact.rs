//! Redaction of sensitive content before it reaches transcripts, logs, or models.

use regex::Regex;
use std::sync::LazyLock;

static API_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(sk-[a-z0-9_\-]{16,}|sk-ant-[a-z0-9_\-]{16,}|AC[0-9a-f]{32}|SK[0-9a-f]{32})\b").expect("valid regex")
});
static CARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:\d[ -]?){13,19}\b").expect("valid regex"));
static PASSWORD_PHRASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(password|passcode|pin|mfa code|recovery code)\s*(is|:)?\s*\S+").expect("valid regex"));

/// Redact secrets that should never be persisted in transcripts or logs.
pub fn redact_text(input: &str) -> String {
    let s = API_KEY.replace_all(input, "[REDACTED_KEY]");
    let s = CARD.replace_all(&s, "[REDACTED_NUMBER]");
    let s = PASSWORD_PHRASE.replace_all(&s, "$1 [REDACTED]");
    s.into_owned()
}

/// Mask a phone number for display/logging: `+15551234567` → `+1555***4567`.
pub fn mask_phone(phone: &str) -> String {
    let chars: Vec<char> = phone.chars().collect();
    if chars.len() <= 6 {
        return "***".into();
    }
    let head: String = chars[..chars.len().min(5)].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}***{tail}")
}

/// Mask an email address: `jane.doe@example.com` → `j***@example.com`.
pub fn mask_email(email: &str) -> String {
    match email.split_once('@') {
        Some((user, domain)) if !user.is_empty() => {
            let first = user.chars().next().unwrap_or('*');
            format!("{first}***@{domain}")
        }
        _ => "***".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_keys_and_passwords() {
        let out = redact_text("my password is hunter2 and key sk-ant-abcdefghijklmnopqrstu");
        assert!(!out.contains("hunter2"));
        assert!(!out.contains("sk-ant-abcdefghijklmnopqrstu"));
    }

    #[test]
    fn redacts_card_numbers() {
        assert!(!redact_text("card 4111 1111 1111 1111 ok").contains("4111 1111"));
    }

    #[test]
    fn masks() {
        assert_eq!(mask_phone("+15551234567"), "+1555***4567");
        assert_eq!(mask_email("jane@example.com"), "j***@example.com");
    }
}
