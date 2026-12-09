//! Twilio ConversationRelay support: WebSocket message types, TwiML generation,
//! and request signature validation.
//!
//! Message shapes follow
//! <https://www.twilio.com/docs/voice/conversationrelay/websocket-messages>
//! (verified 2026-12-09; see `docs/external-apis.md`).

pub mod messages;
pub mod signature;
pub mod twiml;

pub use messages::{InboundMessage, OutboundMessage};
pub use signature::{SignatureValidator, validate_signature};

/// Capabilities exposed by the Twilio ConversationRelay provider.
pub fn capabilities() -> TelephonyCapabilities {
    TelephonyCapabilities {
        streaming_text: true,
        interruption_events: true,
        dtmf: true,
        human_transfer: true,
        recording: false,
        outbound_calls: false,
        session_reconnect: true,
    }
}

/// Provider capability discovery. Not every telephony provider supports every feature.
#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct TelephonyCapabilities {
    pub streaming_text: bool,
    pub interruption_events: bool,
    pub dtmf: bool,
    pub human_transfer: bool,
    pub recording: bool,
    pub outbound_calls: bool,
    pub session_reconnect: bool,
}
