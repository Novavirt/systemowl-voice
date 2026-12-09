//! Minimal, escaping-correct TwiML generation.

use std::fmt::Write;

pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// `<Connect action><ConversationRelay .../></Connect>` configuration.
#[derive(Debug, Clone, Default)]
pub struct ConversationRelayConfig {
    /// `wss://` URL of our relay endpoint.
    pub url: String,
    /// URL Twilio requests when the `<Connect>` verb ends.
    pub action_url: Option<String>,
    pub welcome_greeting: Option<String>,
    /// `none`, `dtmf`, `speech`, or `any`.
    pub welcome_greeting_interruptible: Option<String>,
    pub language: Option<String>,
    pub tts_provider: Option<String>,
    pub voice: Option<String>,
    pub transcription_provider: Option<String>,
    pub interruptible: Option<String>,
    pub dtmf_detection: bool,
    pub application_reconnect: bool,
    pub hints: Option<String>,
    /// `<Parameter>` children delivered in `setup.customParameters`.
    pub parameters: Vec<(String, String)>,
}

impl ConversationRelayConfig {
    pub fn to_twiml(&self) -> String {
        let mut attrs = String::new();
        let mut attr = |k: &str, v: &str| {
            let _ = write!(attrs, " {k}=\"{}\"", xml_escape(v));
        };
        attr("url", &self.url);
        if let Some(v) = &self.welcome_greeting {
            attr("welcomeGreeting", v);
        }
        if let Some(v) = &self.welcome_greeting_interruptible {
            attr("welcomeGreetingInterruptible", v);
        }
        if let Some(v) = &self.language {
            attr("language", v);
        }
        if let Some(v) = &self.tts_provider {
            attr("ttsProvider", v);
        }
        if let Some(v) = &self.voice {
            attr("voice", v);
        }
        if let Some(v) = &self.transcription_provider {
            attr("transcriptionProvider", v);
        }
        if let Some(v) = &self.interruptible {
            attr("interruptible", v);
        }
        if self.dtmf_detection {
            attr("dtmfDetection", "true");
        }
        if self.application_reconnect {
            attr("applicationReconnect", "true");
        }
        if let Some(v) = &self.hints {
            attr("hints", v);
        }

        let mut out = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><Response>"#);
        match &self.action_url {
            Some(a) => {
                let _ = write!(out, r#"<Connect action="{}">"#, xml_escape(a));
            }
            None => out.push_str("<Connect>"),
        }
        if self.parameters.is_empty() {
            let _ = write!(out, "<ConversationRelay{attrs}/>");
        } else {
            let _ = write!(out, "<ConversationRelay{attrs}>");
            for (k, v) in &self.parameters {
                let _ = write!(out, r#"<Parameter name="{}" value="{}"/>"#, xml_escape(k), xml_escape(v));
            }
            out.push_str("</ConversationRelay>");
        }
        out.push_str("</Connect></Response>");
        out
    }
}

/// `<Say>` a message then hang up (used for rejections and failures).
pub fn say_and_hangup(message: &str) -> String {
    format!(r#"<?xml version="1.0" encoding="UTF-8"?><Response><Say>{}</Say><Hangup/></Response>"#, xml_escape(message))
}

/// Announce, then `<Dial>` a PSTN number or SIP URI for human handoff. If the
/// dial fails Twilio requests `action_url` with `DialCallStatus`.
pub fn dial(announcement: Option<&str>, target: &DialTarget, action_url: Option<&str>, timeout_secs: u32) -> String {
    let mut out = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><Response>"#);
    if let Some(a) = announcement {
        let _ = write!(out, "<Say>{}</Say>", xml_escape(a));
    }
    let action = action_url.map(|a| format!(r#" action="{}""#, xml_escape(a))).unwrap_or_default();
    let _ = write!(out, r#"<Dial timeout="{timeout_secs}"{action}>"#);
    match target {
        DialTarget::Number(n) => {
            let _ = write!(out, "<Number>{}</Number>", xml_escape(n));
        }
        DialTarget::Sip(uri) => {
            let _ = write!(out, "<Sip>{}</Sip>", xml_escape(uri));
        }
    }
    out.push_str("</Dial></Response>");
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialTarget {
    Number(String),
    Sip(String),
}

pub fn empty_response() -> String {
    r#"<?xml version="1.0" encoding="UTF-8"?><Response/>"#.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_relay_twiml() {
        let x = ConversationRelayConfig {
            url: "wss://voice.example.com/twilio/relay?s=1&t=2".into(),
            action_url: Some("https://voice.example.com/twilio/connect-action?s=1".into()),
            welcome_greeting: Some("Hi, I'm an AI assistant for Acme \"IT\" & co.".into()),
            dtmf_detection: true,
            parameters: vec![("callSessionId".into(), "abc".into())],
            ..Default::default()
        }
        .to_twiml();
        assert!(x.contains(r#"url="wss://voice.example.com/twilio/relay?s=1&amp;t=2""#), "{x}");
        assert!(x.contains(r#"welcomeGreeting="Hi, I&apos;m an AI assistant for Acme &quot;IT&quot; &amp; co.""#), "{x}");
        assert!(x.contains(r#"<Connect action="https://voice.example.com/twilio/connect-action?s=1">"#));
        assert!(x.contains(r#"dtmfDetection="true""#));
        assert!(x.contains(r#"<Parameter name="callSessionId" value="abc"/>"#));
        assert!(x.ends_with("</ConversationRelay></Connect></Response>"));
    }

    #[test]
    fn dial_and_say() {
        let x = dial(Some("Connecting you"), &DialTarget::Number("+15555550123".into()), Some("https://x/a"), 20);
        assert!(x.contains("<Number>+15555550123</Number>"));
        assert!(x.contains(r#"<Dial timeout="20" action="https://x/a">"#));
        assert!(say_and_hangup("<bad>").contains("&lt;bad&gt;"));
    }
}
