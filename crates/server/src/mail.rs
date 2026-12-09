//! Outbound email (verification codes, account emails).
//!
//! Email bodies may contain one-time codes or tokens, so they are never logged.

use async_trait::async_trait;
use lettre::message::{Mailbox, header::ContentType};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct Email {
    pub to: String,
    pub subject: String,
    pub body: String,
}

#[async_trait]
pub trait Mailer: Send + Sync {
    async fn send(&self, email: Email) -> Result<(), String>;
}

pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpMailer {
    /// `url` examples: `smtp://localhost:1025`, `smtps://user:pass@smtp.example.com`.
    pub fn new(url: &str, from: &str) -> anyhow::Result<Self> {
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(url)?.build();
        Ok(Self { transport, from: from.parse()? })
    }
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send(&self, email: Email) -> Result<(), String> {
        let msg = Message::builder()
            .from(self.from.clone())
            .to(email.to.parse().map_err(|_| "invalid recipient".to_string())?)
            .subject(email.subject.clone())
            .header(ContentType::TEXT_PLAIN)
            .body(email.body)
            .map_err(|e| e.to_string())?;
        self.transport.send(msg).await.map(|_| ()).map_err(|e| {
            tracing::warn!(error = %e, "SMTP send failed");
            "email delivery failed".to_string()
        })
    }
}

/// Development mailer: records that a message was sent without logging its body.
pub struct LogMailer;

#[async_trait]
impl Mailer for LogMailer {
    async fn send(&self, email: Email) -> Result<(), String> {
        tracing::info!(to = %systemowl_domain::redact::mask_email(&email.to), subject = %email.subject,
            "email not sent: SMTP_URL is not configured");
        Ok(())
    }
}

/// Test mailer capturing messages in memory.
#[derive(Default)]
pub struct MemoryMailer {
    pub sent: Mutex<Vec<Email>>,
}

#[async_trait]
impl Mailer for MemoryMailer {
    async fn send(&self, email: Email) -> Result<(), String> {
        self.sent.lock().map_err(|_| "poisoned")?.push(email);
        Ok(())
    }
}
