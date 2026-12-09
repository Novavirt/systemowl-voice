//! ConversationRelay WebSocket messages.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Messages Twilio sends to our WebSocket server.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum InboundMessage {
    Setup(Box<Setup>),
    Prompt(Prompt),
    Interrupt(Interrupt),
    Dtmf(Dtmf),
    Info(Info),
    Error(ErrorMessage),
    /// Unknown message types are tolerated (forward compatibility).
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Setup {
    pub session_id: String,
    pub account_sid: String,
    pub parent_call_sid: String,
    pub call_sid: String,
    pub from: String,
    pub to: String,
    pub forwarded_from: String,
    pub call_type: String,
    pub caller_name: String,
    pub direction: String,
    pub call_status: String,
    pub custom_parameters: HashMap<String, String>,
    /// Present only with `applicationReconnect="true"`: `initial` or `reconnect`.
    pub connection_type: Option<String>,
    pub reconnect_attempt: Option<u32>,
}

impl Setup {
    pub fn is_reconnect(&self) -> bool {
        self.connection_type.as_deref() == Some("reconnect")
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Prompt {
    pub voice_prompt: String,
    pub lang: String,
    /// `true` when the caller's turn is complete.
    pub last: bool,
    pub turn_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Interrupt {
    /// Text that had been spoken before the caller interrupted.
    pub utterance_until_interrupt: String,
    pub duration_until_interrupt_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Dtmf {
    pub digit: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Info {
    pub name: String,
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ErrorMessage {
    pub description: String,
}

/// Messages our server sends to Twilio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum OutboundMessage {
    Text {
        token: String,
        last: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        interruptible: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        preemptible: Option<bool>,
    },
    Play {
        source: String,
        #[serde(rename = "loop", skip_serializing_if = "Option::is_none")]
        loop_count: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        preemptible: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        interruptible: Option<bool>,
    },
    SendDigits {
        digits: String,
    },
    End {
        /// JSON-encoded string delivered to the `<Connect action>` callback as `HandoffData`.
        #[serde(rename = "handoffData", skip_serializing_if = "Option::is_none")]
        handoff_data: Option<String>,
    },
}

impl OutboundMessage {
    pub fn token(token: impl Into<String>, last: bool) -> Self {
        OutboundMessage::Text { token: token.into(), last, lang: None, interruptible: None, preemptible: None }
    }
    /// A non-interruptible utterance (e.g. legal disclosures).
    pub fn uninterruptible(token: impl Into<String>, last: bool) -> Self {
        OutboundMessage::Text { token: token.into(), last, lang: None, interruptible: Some(false), preemptible: None }
    }
    pub fn end(handoff: Option<serde_json::Value>) -> Self {
        OutboundMessage::End { handoff_data: handoff.map(|v| v.to_string()) }
    }
    pub fn to_json(&self) -> String {
        // Serialization of these plain structs cannot fail.
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Parse a frame received from Twilio.
pub fn parse_inbound(text: &str) -> Result<InboundMessage, serde_json::Error> {
    serde_json::from_str(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_setup() {
        let raw = r#"{"type":"setup","sessionId":"VX123","accountSid":"AC123","parentCallSid":"",
            "callSid":"CA123","from":"+15555550100","to":"+15555550199","forwardedFrom":"+15555550199",
            "callerName":"","direction":"inbound","callType":"PSTN","callStatus":"RINGING",
            "customParameters":{"agent":"general"}}"#;
        match parse_inbound(raw).unwrap() {
            InboundMessage::Setup(s) => {
                assert_eq!(s.call_sid, "CA123");
                assert_eq!(s.from, "+15555550100");
                assert_eq!(s.custom_parameters.get("agent").unwrap(), "general");
                assert!(!s.is_reconnect());
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn parses_reconnect_setup() {
        let raw = r#"{"type":"setup","sessionId":"VX1","callSid":"CA1","connectionType":"reconnect","reconnectAttempt":1}"#;
        match parse_inbound(raw).unwrap() {
            InboundMessage::Setup(s) => {
                assert!(s.is_reconnect());
                assert_eq!(s.reconnect_attempt, Some(1));
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn parses_prompt_interrupt_dtmf_error() {
        assert_eq!(
            parse_inbound(r#"{"type":"prompt","voicePrompt":"My VPN is down","lang":"en-US","last":true}"#).unwrap(),
            InboundMessage::Prompt(Prompt { voice_prompt: "My VPN is down".into(), lang: "en-US".into(), last: true, turn_state: None })
        );
        assert_eq!(
            parse_inbound(r#"{"type":"interrupt","utteranceUntilInterrupt":"Life is a complex set of","durationUntilInterruptMs":460}"#)
                .unwrap(),
            InboundMessage::Interrupt(Interrupt {
                utterance_until_interrupt: "Life is a complex set of".into(),
                duration_until_interrupt_ms: 460
            })
        );
        assert_eq!(parse_inbound(r#"{"type":"dtmf","digit":"1"}"#).unwrap(), InboundMessage::Dtmf(Dtmf { digit: "1".into() }));
        assert!(matches!(
            parse_inbound(r#"{"type":"error","description":"Invalid message received: ... code: 64107"}"#).unwrap(),
            InboundMessage::Error(_)
        ));
        assert_eq!(parse_inbound(r#"{"type":"somethingNew","x":1}"#).unwrap(), InboundMessage::Unknown);
    }

    #[test]
    fn serializes_outbound() {
        assert_eq!(OutboundMessage::token("Hello ", false).to_json(), r#"{"type":"text","token":"Hello ","last":false}"#);
        let end = OutboundMessage::end(Some(serde_json::json!({"reason":"transfer"}))).to_json();
        let v: serde_json::Value = serde_json::from_str(&end).unwrap();
        assert_eq!(v["type"], "end");
        assert_eq!(v["handoffData"], r#"{"reason":"transfer"}"#);
        let play = OutboundMessage::Play { source: "https://x/y.mp3".into(), loop_count: Some(2), preemptible: None, interruptible: None }
            .to_json();
        let v: serde_json::Value = serde_json::from_str(&play).unwrap();
        assert_eq!(v["loop"], 2);
        assert_eq!(v["type"], "play");
        let digits = OutboundMessage::SendDigits { digits: "1234#".into() }.to_json();
        assert!(digits.contains(r#""type":"sendDigits""#));
    }
}
