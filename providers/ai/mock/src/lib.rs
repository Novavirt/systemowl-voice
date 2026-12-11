//! Deterministic AI provider for development and automated tests.
//!
//! Two modes:
//! - **Scripted**: replies are popped from a queue in order.
//! - **Responder**: a closure computes the reply from the request.
//!
//! Text is streamed word by word with an optional per-token delay so that
//! interruption and cancellation behaviour can be exercised.

use async_trait::async_trait;
use futures::StreamExt;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use systemowl_domain::ai::*;

type Responder = dyn Fn(&ChatRequest) -> ChatMessage + Send + Sync;

#[derive(Clone)]
pub struct MockAi {
    inner: Arc<Inner>,
}

struct Inner {
    script: Mutex<VecDeque<Result<ChatMessage, String>>>,
    responder: Option<Box<Responder>>,
    token_delay: Duration,
    requests: Mutex<Vec<ChatRequest>>,
}

impl MockAi {
    pub fn scripted(replies: Vec<ChatMessage>) -> Self {
        Self::build(replies.into_iter().map(Ok).collect(), None, Duration::ZERO)
    }

    pub fn responder(f: impl Fn(&ChatRequest) -> ChatMessage + Send + Sync + 'static) -> Self {
        Self::build(VecDeque::new(), Some(Box::new(f)), Duration::ZERO)
    }

    fn build(script: VecDeque<Result<ChatMessage, String>>, responder: Option<Box<Responder>>, d: Duration) -> Self {
        Self { inner: Arc::new(Inner { script: Mutex::new(script), responder, token_delay: d, requests: Mutex::new(Vec::new()) }) }
    }

    /// Delay between streamed words (for interruption tests).
    pub fn with_token_delay(self, d: Duration) -> Self {
        let inner = Arc::try_unwrap(self.inner).unwrap_or_else(|_| panic!("configure before cloning"));
        Self { inner: Arc::new(Inner { token_delay: d, ..inner }) }
    }

    /// Queue a provider failure as the next reply. `"timeout"`, `"auth"`, and
    /// `"invalid:<message>"` map to specific errors; anything else is 503.
    pub fn push_error(&self, msg: &str) {
        self.inner.script.lock().unwrap().push_back(Err(msg.to_string()));
    }

    pub fn push(&self, reply: ChatMessage) {
        self.inner.script.lock().unwrap().push_back(Ok(reply));
    }

    /// Requests received so far (for assertions).
    pub fn requests(&self) -> Vec<ChatRequest> {
        self.inner.requests.lock().unwrap().clone()
    }
}

/// Build an assistant message that calls a tool.
pub fn tool_call(id: &str, name: &str, input: serde_json::Value) -> ChatMessage {
    ChatMessage { role: ChatRole::Assistant, content: vec![ContentBlock::ToolUse { id: id.into(), name: name.into(), input }] }
}

/// Assistant message with leading text then a tool call.
pub fn text_then_tool(text: &str, id: &str, name: &str, input: serde_json::Value) -> ChatMessage {
    ChatMessage {
        role: ChatRole::Assistant,
        content: vec![ContentBlock::Text { text: text.into() }, ContentBlock::ToolUse { id: id.into(), name: name.into(), input }],
    }
}

#[async_trait]
impl AiProvider for MockAi {
    fn name(&self) -> &str {
        "mock"
    }

    fn capabilities(&self) -> AiCapabilities {
        AiCapabilities { streaming: true, tool_calling: true, structured_output: false, usage_reporting: true, cancellation: true }
    }

    async fn stream(&self, req: ChatRequest) -> Result<AiStream, AiError> {
        self.inner.requests.lock().unwrap().push(req.clone());
        let reply = match &self.inner.responder {
            Some(f) => Ok(f(&req)),
            None => self
                .inner
                .script
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Ok(ChatMessage::assistant_text("I'm sorry, I have nothing further."))),
        };
        let reply = match reply {
            Ok(r) => r,
            Err(e) if e == "timeout" => return Err(AiError::Timeout),
            Err(e) if e.starts_with("invalid:") => return Err(AiError::InvalidRequest(e["invalid:".len()..].to_string())),
            Err(e) if e == "auth" => return Err(AiError::Auth),
            Err(_) => return Err(AiError::Unavailable { status: 503 }),
        };

        let mut events: Vec<Result<AiEvent, AiError>> = Vec::new();
        for block in &reply.content {
            if let ContentBlock::Text { text } = block {
                for w in text.split_inclusive(' ') {
                    events.push(Ok(AiEvent::TextDelta(w.to_string())));
                }
            }
        }
        let has_tools = reply.content.iter().any(|b| matches!(b, ContentBlock::ToolUse { .. }));
        let out_tokens = reply.text().split_whitespace().count() as u64 + 5;
        let in_tokens = req.messages.iter().map(|m| m.text().len() as u64 / 4).sum::<u64>() + req.system.len() as u64 / 4;
        events.push(Ok(AiEvent::Message(reply)));
        events.push(Ok(AiEvent::Usage(Usage { input_tokens: in_tokens, output_tokens: out_tokens, ..Default::default() })));
        events.push(Ok(AiEvent::Done(if has_tools { StopReason::ToolUse } else { StopReason::EndTurn })));

        let delay = self.inner.token_delay;
        let s = futures::stream::iter(events).then(move |e| async move {
            if !delay.is_zero() && matches!(e, Ok(AiEvent::TextDelta(_))) {
                tokio::time::sleep(delay).await;
            }
            e
        });
        Ok(s.boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> ChatRequest {
        ChatRequest {
            model: "mock".into(),
            system: "sys".into(),
            messages: vec![ChatMessage::user_text("hi")],
            tools: vec![],
            max_tokens: 100,
            effort: None,
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn streams_scripted_text_and_tool_calls() {
        let ai = MockAi::scripted(vec![
            ChatMessage::assistant_text("Hello there friend"),
            tool_call("t1", "lookup_caller", serde_json::json!({})),
        ]);
        let evs: Vec<_> = ai.stream(req()).await.unwrap().collect().await;
        let text: String = evs
            .iter()
            .filter_map(|e| match e {
                Ok(AiEvent::TextDelta(t)) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Hello there friend");
        assert!(matches!(evs.last(), Some(Ok(AiEvent::Done(StopReason::EndTurn)))));

        let evs: Vec<_> = ai.stream(req()).await.unwrap().collect().await;
        assert!(matches!(evs.last(), Some(Ok(AiEvent::Done(StopReason::ToolUse)))));
        assert_eq!(ai.requests().len(), 2);
    }

    #[tokio::test]
    async fn errors_are_reported() {
        let ai = MockAi::scripted(vec![]);
        ai.push_error("boom");
        assert!(matches!(ai.stream(req()).await, Err(AiError::Unavailable { .. })));
    }
}
