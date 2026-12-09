//! Scripted ConversationRelay client. Speaks the same WebSocket protocol as
//! Twilio so the full call path can be exercised in tests and local demos
//! without paid Twilio usage.

use anyhow::{Context, Result, bail};
use futures::{SinkExt, StreamExt};
use serde_json::json;
use std::time::Duration;
use systemowl_telephony_twilio::messages::OutboundMessage;
use systemowl_telephony_twilio::signature::sign;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

pub struct RelayClient {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    pub ended: Option<Option<String>>,
}

/// Result of one agent talk cycle.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub text: String,
    /// `Some(handoffData)` if the server sent `end`.
    pub end: Option<Option<String>>,
}

impl RelayClient {
    /// Connect to `connect_url`, signing the handshake for `signed_url` (the
    /// public URL Twilio would have used) with `auth_token`.
    pub async fn connect(connect_url: &str, signed_url: &str, auth_token: &str) -> Result<Self> {
        let mut req = connect_url.into_client_request()?;
        req.headers_mut().insert("x-twilio-signature", sign(auth_token, signed_url, &[]).parse()?);
        let (ws, _) = connect_async(req).await.context("websocket connect")?;
        Ok(Self { ws, ended: None })
    }

    async fn send(&mut self, v: serde_json::Value) -> Result<()> {
        self.ws.send(Message::Text(v.to_string().into())).await?;
        Ok(())
    }

    pub async fn setup(&mut self, call_sid: &str, from: &str, to: &str) -> Result<()> {
        self.send(json!({"type": "setup", "sessionId": format!("VX{call_sid}"), "accountSid": "ACtest", "parentCallSid": "",
            "callSid": call_sid, "from": from, "to": to, "forwardedFrom": to, "callerName": "", "direction": "inbound",
            "callType": "PSTN", "callStatus": "RINGING", "customParameters": {}}))
            .await
    }

    pub async fn prompt(&mut self, text: &str) -> Result<()> {
        self.send(json!({"type": "prompt", "voicePrompt": text, "lang": "en-US", "last": true})).await
    }

    pub async fn interrupt(&mut self, spoken: &str) -> Result<()> {
        self.send(json!({"type": "interrupt", "utteranceUntilInterrupt": spoken, "durationUntilInterruptMs": 500})).await
    }

    pub async fn dtmf(&mut self, digit: &str) -> Result<()> {
        self.send(json!({"type": "dtmf", "digit": digit})).await
    }

    /// Read messages until a `text` with `last: true` or an `end`.
    pub async fn read_reply(&mut self, timeout: Duration) -> Result<Reply> {
        let mut reply = Reply::default();
        loop {
            let msg = tokio::time::timeout(timeout, self.ws.next()).await.context("timed out waiting for agent")?;
            let Some(msg) = msg else {
                if reply.end.is_none() && reply.text.is_empty() {
                    bail!("socket closed");
                }
                return Ok(reply);
            };
            let Message::Text(t) = msg? else { continue };
            match serde_json::from_str::<OutboundMessage>(&t)? {
                OutboundMessage::Text { token, last, .. } => {
                    reply.text.push_str(&token);
                    if last {
                        // An `end` may immediately follow the final token.
                        if let Ok(Some(Ok(Message::Text(t2)))) = tokio::time::timeout(Duration::from_millis(300), self.ws.next()).await
                            && let Ok(OutboundMessage::End { handoff_data }) = serde_json::from_str::<OutboundMessage>(&t2)
                        {
                            reply.end = Some(handoff_data.clone());
                            self.ended = Some(handoff_data);
                        }
                        return Ok(reply);
                    }
                }
                OutboundMessage::End { handoff_data } => {
                    reply.end = Some(handoff_data.clone());
                    self.ended = Some(handoff_data);
                    return Ok(reply);
                }
                _ => {}
            }
        }
    }

    /// Say something and wait for the agent's reply.
    pub async fn say(&mut self, text: &str) -> Result<Reply> {
        self.prompt(text).await?;
        self.read_reply(Duration::from_secs(15)).await
    }

    pub async fn hangup(mut self) -> Result<()> {
        let _ = self.ws.close(None).await;
        Ok(())
    }
}
