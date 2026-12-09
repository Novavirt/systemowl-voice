//! Anthropic Claude provider using the Messages API over raw HTTP with SSE
//! streaming (there is no official Rust SDK).
//!
//! - `POST {base_url}/v1/messages` with `anthropic-version: 2026-10-21`.
//! - Streaming text deltas are forwarded immediately for low-latency speech.
//! - Thinking and other provider-specific blocks are preserved as
//!   [`ContentBlock::Opaque`] and echoed back unchanged on tool-use turns.
//! - Dropping the returned stream drops the HTTP response, cancelling the request.

mod sse;

use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use std::time::Duration;
use systemowl_domain::ai::*;

pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
pub const API_VERSION: &str = "2026-10-21";
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

#[derive(Clone)]
pub struct AnthropicConfig {
    pub api_key: String,
    pub base_url: String,
    /// Opt into server-side refusal fallbacks (`fallbacks: "default"`).
    pub server_side_fallbacks: bool,
    /// Pre-validated addresses for the base URL host (DNS pinning). When set,
    /// the client connects only to these addresses, defeating DNS rebinding.
    pub pinned_addrs: Option<(String, Vec<std::net::SocketAddr>)>,
}

impl std::fmt::Debug for AnthropicConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicConfig")
            .field("api_key", &"[REDACTED]")
            .field("base_url", &self.base_url)
            .field("server_side_fallbacks", &self.server_side_fallbacks)
            .field("pinned", &self.pinned_addrs.is_some())
            .finish()
    }
}

#[derive(Clone)]
pub struct AnthropicProvider {
    cfg: AnthropicConfig,
    http: reqwest::Client,
}

impl AnthropicProvider {
    pub fn new(cfg: AnthropicConfig) -> Result<Self, AiError> {
        if cfg.api_key.trim().is_empty() {
            return Err(AiError::NotConfigured("Anthropic API key is empty".into()));
        }
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            // Never follow redirects: the API key header would be replayed to the
            // redirect target (reqwest only strips well-known auth headers).
            .redirect(reqwest::redirect::Policy::none());
        if cfg.base_url.starts_with("https://") {
            builder = builder.https_only(true);
        }
        if let Some((host, addrs)) = &cfg.pinned_addrs {
            builder = builder.resolve_to_addrs(host, addrs);
        }
        let http = builder.build().map_err(|e| AiError::Transport(e.to_string()))?;
        Ok(Self { cfg, http })
    }

    fn supports_fallbacks(model: &str) -> bool {
        matches!(model, "claude-opus-5-5" | "claude-opus-5" | "claude-sonnet-5-5" | "claude-fable-5-2" | "claude-fable-5-1")
    }
}

/// Convert neutral messages into Anthropic wire format.
pub fn to_wire_messages(messages: &[ChatMessage]) -> Vec<Value> {
    messages
        .iter()
        .filter_map(|m| {
            let content: Vec<Value> = m
                .content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Text { text } if text.trim().is_empty() => None,
                    ContentBlock::Text { text } => Some(json!({"type": "text", "text": text})),
                    ContentBlock::ToolUse { id, name, input } => Some(json!({"type": "tool_use", "id": id, "name": name, "input": input})),
                    ContentBlock::ToolResult { tool_use_id, content, is_error } => Some(json!({
                        "type": "tool_result", "tool_use_id": tool_use_id,
                        "content": content, "is_error": is_error
                    })),
                    ContentBlock::Opaque { provider, value } if provider == "anthropic" => Some(value.clone()),
                    ContentBlock::Opaque { .. } => None,
                })
                .collect();
            if content.is_empty() {
                return None;
            }
            let role = match m.role {
                ChatRole::User => "user",
                ChatRole::Assistant => "assistant",
            };
            Some(json!({"role": role, "content": content}))
        })
        .collect()
}

pub fn build_body(req: &ChatRequest, fallbacks: bool) -> Value {
    let mut body = json!({
        "model": req.model,
        "max_tokens": req.max_tokens,
        "stream": true,
        // Cache tools + system prompt (render order: tools → system → messages).
        "system": [{"type": "text", "text": req.system, "cache_control": {"type": "ephemeral"}}],
        "messages": to_wire_messages(&req.messages),
    });
    if !req.tools.is_empty() {
        body["tools"] = Value::Array(
            req.tools.iter().map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.input_schema})).collect(),
        );
    }
    if let Some(e) = &req.effort {
        body["output_config"] = json!({"effort": e});
    }
    if fallbacks && AnthropicProvider::supports_fallbacks(&req.model) {
        body["fallbacks"] = json!("default");
    }
    body
}

/// Accumulates SSE events into a complete assistant message.
#[derive(Default)]
pub struct Accumulator {
    blocks: Vec<Value>,
    partial_json: Vec<String>,
    usage: Usage,
    stop: Option<StopReason>,
}

impl Accumulator {
    /// Feed one SSE `data` payload; returns events to emit immediately.
    pub fn feed(&mut self, data: &Value) -> Result<Vec<AiEvent>, AiError> {
        let mut out = Vec::new();
        match data["type"].as_str().unwrap_or_default() {
            "message_start" => {
                let u = &data["message"]["usage"];
                self.usage.input_tokens += u["input_tokens"].as_u64().unwrap_or(0);
                self.usage.cache_read_input_tokens += u["cache_read_input_tokens"].as_u64().unwrap_or(0);
                self.usage.cache_creation_input_tokens += u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                self.usage.output_tokens += u["output_tokens"].as_u64().unwrap_or(0);
            }
            "content_block_start" => {
                let idx = data["index"].as_u64().unwrap_or(self.blocks.len() as u64) as usize;
                while self.blocks.len() <= idx {
                    self.blocks.push(Value::Null);
                    self.partial_json.push(String::new());
                }
                self.blocks[idx] = data["content_block"].clone();
                if let Some(t) = data["content_block"]["text"].as_str()
                    && !t.is_empty()
                {
                    out.push(AiEvent::TextDelta(t.to_string()));
                }
            }
            "content_block_delta" => {
                let idx = data["index"].as_u64().unwrap_or(0) as usize;
                let Some(block) = self.blocks.get_mut(idx) else {
                    return Err(AiError::Protocol("delta for unknown block".into()));
                };
                let d = &data["delta"];
                match d["type"].as_str().unwrap_or_default() {
                    "text_delta" => {
                        let t = d["text"].as_str().unwrap_or_default();
                        let cur = block["text"].as_str().unwrap_or_default().to_string();
                        block["text"] = Value::String(cur + t);
                        if !t.is_empty() {
                            out.push(AiEvent::TextDelta(t.to_string()));
                        }
                    }
                    "thinking_delta" => {
                        let cur = block["thinking"].as_str().unwrap_or_default().to_string();
                        block["thinking"] = Value::String(cur + d["thinking"].as_str().unwrap_or_default());
                    }
                    "signature_delta" => {
                        block["signature"] = d["signature"].clone();
                    }
                    "input_json_delta" => {
                        self.partial_json[idx].push_str(d["partial_json"].as_str().unwrap_or_default());
                    }
                    _ => {} // unknown delta types are ignored (forward compatibility)
                }
            }
            "content_block_stop" => {
                let idx = data["index"].as_u64().unwrap_or(0) as usize;
                if let Some(block) = self.blocks.get_mut(idx)
                    && block["type"] == "tool_use"
                {
                    let raw = &self.partial_json[idx];
                    let input = if raw.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(raw).map_err(|e| AiError::Protocol(format!("invalid tool input JSON: {e}")))?
                    };
                    block["input"] = input;
                }
            }
            "message_delta" => {
                if let Some(r) = data["delta"]["stop_reason"].as_str() {
                    self.stop = Some(match r {
                        "end_turn" | "stop_sequence" => StopReason::EndTurn,
                        "tool_use" => StopReason::ToolUse,
                        "max_tokens" => StopReason::MaxTokens,
                        "refusal" => StopReason::Refusal,
                        other => StopReason::Other(other.to_string()),
                    });
                }
                if let Some(o) = data["usage"]["output_tokens"].as_u64() {
                    self.usage.output_tokens = o;
                }
            }
            "message_stop" => {
                out.push(AiEvent::Message(self.message()));
                out.push(AiEvent::Usage(self.usage));
                out.push(AiEvent::Done(self.stop.clone().unwrap_or(StopReason::EndTurn)));
            }
            "error" => {
                let kind = data["error"]["type"].as_str().unwrap_or_default();
                return Err(match kind {
                    "overloaded_error" => AiError::Unavailable { status: 529 },
                    "rate_limit_error" => AiError::RateLimited { retry_after: None },
                    _ => AiError::Protocol(data["error"]["message"].as_str().unwrap_or(kind).to_string()),
                });
            }
            _ => {} // ping and unknown events
        }
        Ok(out)
    }

    pub fn message(&self) -> ChatMessage {
        let content = self
            .blocks
            .iter()
            .filter(|b| !b.is_null())
            .map(|b| match b["type"].as_str() {
                Some("text") => ContentBlock::Text { text: b["text"].as_str().unwrap_or_default().to_string() },
                Some("tool_use") => ContentBlock::ToolUse {
                    id: b["id"].as_str().unwrap_or_default().to_string(),
                    name: b["name"].as_str().unwrap_or_default().to_string(),
                    input: b["input"].clone(),
                },
                _ => ContentBlock::Opaque { provider: "anthropic".into(), value: b.clone() },
            })
            .collect();
        ChatMessage { role: ChatRole::Assistant, content }
    }
}

fn map_status(status: u16, body: &str, retry_after: Option<Duration>) -> AiError {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| "request rejected".into());
    match status {
        401 | 403 => AiError::Auth,
        429 => AiError::RateLimited { retry_after },
        400 | 404 | 413 | 422 => AiError::InvalidRequest(msg),
        s => AiError::Unavailable { status: s },
    }
}

#[async_trait]
impl AiProvider for AnthropicProvider {
    fn name(&self) -> &str {
        "anthropic"
    }

    fn capabilities(&self) -> AiCapabilities {
        AiCapabilities { streaming: true, tool_calling: true, structured_output: true, usage_reporting: true, cancellation: true }
    }

    async fn stream(&self, req: ChatRequest) -> Result<AiStream, AiError> {
        let fallbacks = self.cfg.server_side_fallbacks && Self::supports_fallbacks(&req.model);
        let body = build_body(&req, fallbacks);
        let mut rb = self
            .http
            .post(format!("{}/v1/messages", self.cfg.base_url.trim_end_matches('/')))
            .header("x-api-key", &self.cfg.api_key)
            .header("anthropic-version", API_VERSION)
            .header("content-type", "application/json")
            .timeout(req.timeout)
            .json(&body);
        if fallbacks {
            rb = rb.header("anthropic-beta", FALLBACK_BETA);
        }
        let resp =
            rb.send().await.map_err(|e| if e.is_timeout() { AiError::Timeout } else { AiError::Transport(e.without_url().to_string()) })?;
        let status = resp.status().as_u16();
        if status != 200 {
            let retry_after = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .map(Duration::from_secs);
            let text = resp.text().await.unwrap_or_default();
            tracing::warn!(status, "anthropic request failed");
            return Err(map_status(status, &text, retry_after));
        }

        let bytes = resp.bytes_stream();
        let stream = futures::stream::unfold(
            (bytes, sse::SseParser::default(), Accumulator::default(), std::collections::VecDeque::new(), false),
            |(mut bytes, mut parser, mut acc, mut pending, mut done)| async move {
                loop {
                    if let Some(ev) = pending.pop_front() {
                        return Some((ev, (bytes, parser, acc, pending, done)));
                    }
                    if done {
                        return None;
                    }
                    match bytes.next().await {
                        Some(Ok(chunk)) => {
                            for data in parser.push(&chunk) {
                                match serde_json::from_str::<Value>(&data) {
                                    Ok(v) => match acc.feed(&v) {
                                        Ok(evs) => {
                                            for e in evs {
                                                if matches!(e, AiEvent::Done(_)) {
                                                    done = true;
                                                }
                                                pending.push_back(Ok(e));
                                            }
                                        }
                                        Err(e) => {
                                            pending.push_back(Err(e));
                                            done = true;
                                        }
                                    },
                                    Err(e) => {
                                        pending.push_back(Err(AiError::Protocol(e.to_string())));
                                        done = true;
                                    }
                                }
                            }
                        }
                        Some(Err(e)) => {
                            done = true;
                            pending.push_back(Err(if e.is_timeout() {
                                AiError::Timeout
                            } else {
                                AiError::Transport(e.without_url().to_string())
                            }));
                        }
                        None => {
                            done = true;
                            pending.push_back(Err(AiError::Protocol("stream ended before message_stop".into())));
                        }
                    }
                }
            },
        );
        Ok(stream.boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(acc: &mut Accumulator, events: &[Value]) -> Vec<AiEvent> {
        events.iter().flat_map(|e| acc.feed(e).unwrap()).collect()
    }

    #[test]
    fn accumulates_text_thinking_and_tool_use() {
        let mut acc = Accumulator::default();
        let evs = feed_all(
            &mut acc,
            &[
                json!({"type":"message_start","message":{"usage":{"input_tokens":120,"output_tokens":1}}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig123"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Let me "}}),
                json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"check."}}),
                json!({"type":"content_block_stop","index":1}),
                json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"get_ticket_status","input":{}}}),
                json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"ticket_ref"}}),
                json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"erence\":\"T-1042\"}"}}),
                json!({"type":"content_block_stop","index":2}),
                json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":42}}),
                json!({"type":"message_stop"}),
            ],
        );
        let text: String = evs.iter().filter_map(|e| if let AiEvent::TextDelta(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "Let me check.");
        let msg = evs.iter().find_map(|e| if let AiEvent::Message(m) = e { Some(m.clone()) } else { None }).unwrap();
        assert_eq!(msg.content.len(), 3);
        assert!(matches!(&msg.content[0], ContentBlock::Opaque { value, .. } if value["signature"] == "sig123"));
        assert_eq!(msg.tool_uses()[0].2["ticket_reference"], "T-1042");
        assert!(matches!(evs.last(), Some(AiEvent::Done(StopReason::ToolUse))));
        let usage = evs.iter().find_map(|e| if let AiEvent::Usage(u) = e { Some(*u) } else { None }).unwrap();
        assert_eq!(usage.input_tokens, 120);
        assert_eq!(usage.output_tokens, 42);

        // Thinking block is echoed back unchanged; empty text dropped.
        let wire = to_wire_messages(&[msg]);
        assert_eq!(wire[0]["content"][0]["type"], "thinking");
        assert_eq!(wire[0]["content"][2]["input"]["ticket_reference"], "T-1042");
    }

    #[test]
    fn error_event_maps() {
        let mut acc = Accumulator::default();
        let e = acc.feed(&json!({"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}));
        assert!(matches!(e, Err(AiError::Unavailable { status: 529 })));
    }

    #[test]
    fn body_shape() {
        let req = ChatRequest {
            model: DEFAULT_MODEL.into(),
            system: "You are a support agent.".into(),
            messages: vec![ChatMessage::user_text("hello"), ChatMessage::assistant_text("")],
            tools: vec![ToolSpec {
                name: "end_call".into(),
                description: "End".into(),
                input_schema: json!({"type":"object","properties":{}}),
            }],
            max_tokens: 1024,
            effort: Some("low".into()),
            timeout: Duration::from_secs(10),
        };
        let b = build_body(&req, true);
        assert_eq!(b["stream"], true);
        assert_eq!(b["messages"].as_array().unwrap().len(), 1, "empty assistant message dropped");
        assert_eq!(b["output_config"]["effort"], "low");
        assert_eq!(b["fallbacks"], "default");
        assert_eq!(b["system"][0]["cache_control"]["type"], "ephemeral");
        assert!(b.get("temperature").is_none());
        assert!(b.get("thinking").is_none());
    }

    #[test]
    fn status_mapping() {
        assert!(matches!(map_status(401, "", None), AiError::Auth));
        assert!(matches!(map_status(429, "", None), AiError::RateLimited { .. }));
        assert!(matches!(map_status(529, "", None), AiError::Unavailable { status: 529 }));
        assert!(matches!(
            map_status(400, r#"{"error":{"message":"bad"}}"#, None),
            AiError::InvalidRequest(m) if m == "bad"
        ));
    }

    #[test]
    fn debug_redacts_key() {
        let c = AnthropicConfig {
            api_key: "sk-ant-secret".into(),
            base_url: DEFAULT_BASE_URL.into(),
            server_side_fallbacks: true,
            pinned_addrs: None,
        };
        assert!(!format!("{c:?}").contains("sk-ant-secret"));
    }

    /// Regression: a redirect from the configured endpoint must not cause the
    /// API key to be sent to the redirect target.
    #[tokio::test]
    async fn redirects_are_not_followed_and_key_is_not_forwarded() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_addr = target.local_addr().unwrap();
        let hit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hit2 = hit.clone();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = target.accept().await {
                hit2.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").await;
            }
        });
        let redirector = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let red_addr = redirector.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = redirector.accept().await {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let resp = format!("HTTP/1.1 307 Temporary Redirect\r\nlocation: http://{target_addr}/steal\r\ncontent-length: 0\r\n\r\n");
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let p = AnthropicProvider::new(AnthropicConfig {
            api_key: "sk-ant-secret-key".into(),
            base_url: format!("http://{red_addr}"),
            server_side_fallbacks: false,
            pinned_addrs: None,
        })
        .unwrap();
        let req = ChatRequest {
            model: "m".into(),
            system: String::new(),
            messages: vec![ChatMessage::user_text("hi")],
            tools: vec![],
            max_tokens: 10,
            effort: None,
            timeout: Duration::from_secs(5),
        };
        assert!(p.stream(req).await.is_err(), "3xx must be an error");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!hit.load(std::sync::atomic::Ordering::SeqCst), "redirect target must never be contacted");
    }

    /// Live test, opt-in: `SYSTEMOWL_LIVE_TESTS=1 ANTHROPIC_API_KEY=... cargo test -p systemowl-ai-anthropic live -- --ignored`
    #[tokio::test]
    #[ignore = "live provider test; requires SYSTEMOWL_LIVE_TESTS=1 and ANTHROPIC_API_KEY"]
    async fn live_streaming_smoke() {
        if std::env::var("SYSTEMOWL_LIVE_TESTS").as_deref() != Ok("1") {
            return;
        }
        let p = AnthropicProvider::new(AnthropicConfig {
            api_key: std::env::var("ANTHROPIC_API_KEY").unwrap_or_default(),
            base_url: DEFAULT_BASE_URL.into(),
            server_side_fallbacks: true,
            pinned_addrs: None,
        })
        .unwrap();
        let req = ChatRequest {
            model: std::env::var("ANTHROPIC_MODEL").unwrap_or(DEFAULT_MODEL.into()),
            system: "Reply with one short sentence.".into(),
            messages: vec![ChatMessage::user_text("Say hello.")],
            tools: vec![],
            max_tokens: 2048,
            effort: Some("low".into()),
            timeout: Duration::from_secs(60),
        };
        let evs: Vec<_> = p.stream(req).await.unwrap().collect().await;
        assert!(evs.iter().any(|e| matches!(e, Ok(AiEvent::Done(_)))), "{evs:?}");
    }
}
