//! Caller verification levels. Caller ID alone never exceeds `Recognized`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerificationLevel {
    /// Nothing is known about the caller.
    Anonymous = 0,
    /// Caller ID matched a known contact, but identity is unproven.
    Recognized = 1,
    /// Caller proved control of a previously registered channel (e.g. email OTP).
    Verified = 2,
    /// Reserved for future sensitive workflows (e.g. second factor).
    Elevated = 3,
}

impl VerificationLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Anonymous => "anonymous",
            Self::Recognized => "recognized",
            Self::Verified => "verified",
            Self::Elevated => "elevated",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "anonymous" => Self::Anonymous,
            "recognized" => Self::Recognized,
            "verified" => Self::Verified,
            "elevated" => Self::Elevated,
            _ => return None,
        })
    }
    pub fn satisfies(&self, required: VerificationLevel) -> bool {
        *self >= required
    }
}

/// Parameters governing one-time verification codes.
#[derive(Debug, Clone, Copy)]
pub struct VerificationPolicy {
    pub code_length: usize,
    pub ttl_seconds: i64,
    pub max_attempts: i32,
    /// Maximum challenges issued to a single contact per hour.
    pub max_challenges_per_hour: i64,
}

impl Default for VerificationPolicy {
    fn default() -> Self {
        Self { code_length: 6, ttl_seconds: 600, max_attempts: 5, max_challenges_per_hour: 3 }
    }
}

/// Normalise spoken digits ("one two three", "1 2 3", "one-two-3") into a digit string.
/// Returns `None` if the utterance contains non-digit words.
pub fn normalize_spoken_code(input: &str) -> Option<String> {
    let mut out = String::new();
    for raw in input.split(|c: char| c.is_whitespace() || c == '-' || c == ',' || c == '.').filter(|s| !s.is_empty()) {
        let w = raw.to_ascii_lowercase();
        if w.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&w);
            continue;
        }
        let d = match w.as_str() {
            "zero" | "oh" | "o" => '0',
            "one" => '1',
            "two" | "to" | "too" => '2',
            "three" => '3',
            "four" | "for" => '4',
            "five" => '5',
            "six" => '6',
            "seven" => '7',
            "eight" => '8',
            "nine" => '9',
            "is" | "it's" | "its" | "the" | "code" | "my" | "um" | "uh" => continue,
            _ => return None,
        };
        out.push(d);
    }
    if out.is_empty() { None } else { Some(out) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering() {
        assert!(VerificationLevel::Verified.satisfies(VerificationLevel::Recognized));
        assert!(!VerificationLevel::Recognized.satisfies(VerificationLevel::Verified));
    }

    #[test]
    fn spoken_codes() {
        assert_eq!(normalize_spoken_code("one two three four five six").as_deref(), Some("123456"));
        assert_eq!(normalize_spoken_code("12 34 56").as_deref(), Some("123456"));
        assert_eq!(normalize_spoken_code("the code is 4, oh, 7").as_deref(), Some("407"));
        assert_eq!(normalize_spoken_code("banana"), None);
    }
}
