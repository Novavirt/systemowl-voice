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

fn digit_word(w: &str) -> Option<char> {
    Some(match w {
        "zero" | "oh" | "o" => '0',
        "one" => '1',
        "two" => '2',
        "three" => '3',
        "four" => '4',
        "five" => '5',
        "six" => '6',
        "seven" => '7',
        "eight" => '8',
        "nine" => '9',
        _ => return None,
    })
}

/// Split an utterance into tokens; each token is either a digit chunk
/// (`Some(digits)`) or a word (`None`).
fn tokenize(input: &str) -> Vec<(String, Option<String>)> {
    // Expand "double five" / "triple 7" into repeated digits first.
    let mut expanded: Vec<String> = Vec::new();
    let mut words = input.split_whitespace().peekable();
    while let Some(w) = words.next() {
        let lw = w.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
        let times = match lw.as_str() {
            "double" => 2,
            "triple" => 3,
            _ => 0,
        };
        if times > 0
            && let Some(next) = words.peek()
        {
            let nl = next.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
            if digit_word(&nl).is_some() || (nl.len() == 1 && nl.chars().all(|c| c.is_ascii_digit())) {
                let n = words.next().unwrap_or_default().to_string();
                for _ in 0..times {
                    expanded.push(n.clone());
                }
                continue;
            }
        }
        expanded.push(w.to_string());
    }
    let input = expanded.join(" ");
    input
        .split(|c: char| c.is_whitespace() || c == '-' || c == ',' || c == '/')
        .filter(|t| !t.is_empty())
        .map(|raw| {
            let core: String = raw.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
            let digits =
                if !core.is_empty() && core.chars().all(|c| c.is_ascii_digit()) { Some(core) } else { digit_word(&core).map(String::from) };
            (raw.to_string(), digits)
        })
        .collect()
}

/// Maximal runs of consecutive digit tokens: (start, end_exclusive, digits).
fn digit_runs(tokens: &[(String, Option<String>)]) -> Vec<(usize, usize, String)> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].1.is_some() {
            let start = i;
            let mut digits = String::new();
            while i < tokens.len()
                && let Some(d) = &tokens[i].1
            {
                digits.push_str(d);
                i += 1;
            }
            runs.push((start, i, digits));
        } else {
            i += 1;
        }
    }
    runs
}

/// Find a verification code spoken or typed **inside** a longer utterance,
/// e.g. "sure, it's one two three, four five six, thanks". Returns the code and
/// the rest of the utterance with the code removed. Only runs of `min..=max`
/// digits are considered; the longest matching run wins.
pub fn extract_code(input: &str, min: usize, max: usize) -> Option<(String, String)> {
    let tokens = tokenize(input);
    let (start, end, code) =
        digit_runs(&tokens).into_iter().filter(|(_, _, d)| (min..=max).contains(&d.len())).max_by_key(|(_, _, d)| d.len())?;
    let remainder: Vec<&str> =
        tokens.iter().enumerate().filter(|(i, _)| *i < start || *i >= end).map(|(_, (raw, _))| raw.as_str()).collect();
    Some((code, remainder.join(" ")))
}

/// Replace every run of at least `min` spoken/typed digits with a placeholder.
/// Used as defense in depth once a code has been issued during a call.
pub fn scrub_digit_runs(input: &str, min: usize) -> String {
    let tokens = tokenize(input);
    let runs: Vec<(usize, usize)> = digit_runs(&tokens).into_iter().filter(|(_, _, d)| d.len() >= min).map(|(s, e, _)| (s, e)).collect();
    if runs.is_empty() {
        return input.to_string();
    }
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if let Some((_, e)) = runs.iter().find(|(s, _)| *s == i) {
            out.push("[digits redacted]");
            i = *e;
        } else {
            out.push(&tokens[i].0);
            i += 1;
        }
    }
    out.join(" ")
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
    fn codes_inside_sentences() {
        let cases = [
            ("Sure, my code is one two three four five six, thanks", "123456"),
            ("yeah it's 123456", "123456"),
            ("ok 123 456 got it", "123456"),
            ("1-2-3-4-5-6", "123456"),
            ("the code they sent was 4 oh 7 1 9 2 I think", "407192"),
            ("123456 and also my printer is broken", "123456"),
            ("it's one double five three triple nine", "1553999"),
        ];
        for (input, code) in cases {
            let (c, rest) = extract_code(input, 4, 10).unwrap_or_else(|| panic!("no code in {input:?}"));
            assert_eq!(c, code, "{input}");
            assert!(!rest.chars().any(|ch| ch.is_ascii_digit()), "remainder leaked digits: {rest:?}");
        }
        assert_eq!(extract_code("123456 and also my printer is broken", 4, 10).unwrap().1, "and also my printer is broken");
        assert!(extract_code("my printer is on floor 2", 4, 10).is_none());
        assert!(extract_code("no digits here", 4, 10).is_none());
    }

    #[test]
    fn scrubbing() {
        assert_eq!(scrub_digit_runs("it was one two three four five six right", 6), "it was [digits redacted] right");
        assert_eq!(scrub_digit_runs("ticket 1042 please", 6), "ticket 1042 please");
    }

    #[test]
    fn spoken_codes() {
        assert_eq!(normalize_spoken_code("one two three four five six").as_deref(), Some("123456"));
        assert_eq!(normalize_spoken_code("12 34 56").as_deref(), Some("123456"));
        assert_eq!(normalize_spoken_code("the code is 4, oh, 7").as_deref(), Some("407"));
        assert_eq!(normalize_spoken_code("banana"), None);
    }
}
