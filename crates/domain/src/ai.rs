//! Provider-neutral AI interface.
//!
//! Providers translate wire formats only; conversation state, tool execution,
//! and policy live in the orchestration crate. Cancellation is by dropping the
//! returned stream, which aborts the underlying HTTP request.

use async_trait::async_trait;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
    /// Provider-specific block that must be echoed back unchanged on the next
    /// request (e.g. Anthropic `thinking` blocks with signatures). Never shown
    /// to callers and never persisted to transcripts.
    Opaque {
        provider: String,
        value: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: Vec<ContentBlock>,
}

impl ChatMessage {
    pub fn user_text(t: impl Into<String>) -> Self {
        Self { role: ChatRole::User, content: vec![ContentBlock::Text { text: t.into() }] }
    }
    pub fn assistant_text(t: impl Into<String>) -> Self {
        Self { role: ChatRole::Assistant, content: vec![ContentBlock::Text { text: t.into() }] }
    }
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }
    pub fn tool_uses(&self) -> Vec<(&str, &str, &Value)> {
        self.content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::ToolUse { id, name, input } => Some((id.as_str(), name.as_str(), input)),
                _ => None,
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema for the tool input (object schema).
    pub input_schema: Value,
}

#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSpec>,
    pub max_tokens: u32,
    /// Provider-neutral effort hint (`low`, `medium`, `high`). Providers that do
    /// not support it ignore it.
    pub effort: Option<String>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_input_tokens: u64,
}

impl Usage {
    pub fn add(&mut self, o: &Usage) {
        self.input_tokens += o.input_tokens;
        self.output_tokens += o.output_tokens;
        self.cache_read_input_tokens += o.cache_read_input_tokens;
        self.cache_creation_input_tokens += o.cache_creation_input_tokens;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal,
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AiEvent {
    /// Incremental assistant text suitable for streaming to TTS.
    TextDelta(String),
    /// The complete assistant message (all blocks, including tool calls and
    /// opaque blocks). Emitted once, before `Done`.
    Message(ChatMessage),
    Usage(Usage),
    Done(StopReason),
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AiCapabilities {
    pub streaming: bool,
    pub tool_calling: bool,
    pub structured_output: bool,
    pub usage_reporting: bool,
    pub cancellation: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("provider is not configured: {0}")]
    NotConfigured(String),
    #[error("request timed out")]
    Timeout,
    #[error("rate limited by provider")]
    RateLimited { retry_after: Option<Duration> },
    #[error("provider overloaded or unavailable ({status})")]
    Unavailable { status: u16 },
    #[error("authentication with provider failed")]
    Auth,
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("transport error: {0}")]
    Transport(String),
    #[error("malformed provider response: {0}")]
    Protocol(String),
}

impl AiError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, AiError::Timeout | AiError::RateLimited { .. } | AiError::Unavailable { .. } | AiError::Transport(_))
    }
}

pub type AiStream = BoxStream<'static, Result<AiEvent, AiError>>;

#[async_trait]
pub trait AiProvider: Send + Sync {
    /// Stable provider identifier (e.g. `anthropic`, `mock`).
    fn name(&self) -> &str;
    fn capabilities(&self) -> AiCapabilities;
    /// Start a streaming completion. Dropping the stream cancels the request.
    async fn stream(&self, req: ChatRequest) -> Result<AiStream, AiError>;
}

/// Retry policy applied by the orchestrator around `AiProvider::stream`
/// (only before the first event is received, so no duplicated speech).
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { max_attempts: 2, base_delay: Duration::from_millis(250) }
    }
}
