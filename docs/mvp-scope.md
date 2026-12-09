# MVP scope (v0.1.0)

Guiding rule: **a reliable end-to-end demonstration beats incomplete secondary features.**

## Mandatory for the hackathon MVP
1. Inbound Twilio call → ConversationRelay → Claude → streamed speech (slice 1).
2. Caller identification → policy-checked tool → local ticket → spoken confirmation (slice 2).
3. Email one-time-code verification that never reaches the model or the transcript.
4. Ticket status for verified callers. Indistinguishable responses for anything else.
5. Approved knowledge retrieval (keyword) with prompt-injection containment.
6. Demo RMM device health and alerts, disclosed as synthetic.
7. Deterministic escalation, live transfer to a configured destination, and
   callback fallback.
8. Business hours with DST and holidays.
9. Multi-tenant isolation (forced RLS), RBAC, audited admin actions.
10. Admin UI for agents (draft/publish), numbers, calls/transcripts, tickets,
    directory, knowledge, hours, escalation, usage, audit, settings.
11. Usage limits that protect a public phone number (concurrency, per-caller
    rate, daily tokens and spend).
12. Mock providers so tests and demos need no paid services.
13. Docker Compose deployment on a single VPS. Documentation and the judge
    testing guide.

## Deferred (documented, not built)
| Feature | Why deferred |
|---|---|
| OpenAI provider | The spec requires one provider end to end first. The trait is ready |
| ConversationRelay `applicationReconnect` session recovery | Needs engine state to outlive the socket. Fallback through `<Connect action>` covers failures |
| SuperOps PSA/RMM data operations | Blocked on verified GraphQL docs and credentials |
| Embedding provider for semantic search | Schema, chunking, and query exist. Keyword search covers the demo |
| PDF/DOCX ingestion | Markdown and text cover the demo knowledge |
| Recording + consent workflows | Recording is disabled by default per spec |
| OIDC/SAML | Roadmap v0.5 |
| Redis-backed distributed rate limiting | A single instance uses the in-process limiter |
| Structured visual escalation-rule editor | The JSON editor with validation works |
| Outbound calls, payments, billing | Excluded by spec |
