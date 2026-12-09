# Twilio Voice AI Hackathon: submission (Track 1: The Voice AI Agent)

**Project:** SystemOwl Voice
**Tagline:** Intelligent conversations. Connected IT support.
**Team:** Novavirt Inc. (design partner: FringeIT LLC)
**License:** MIT ([LICENSE](../../LICENSE))
**Repository:** _to be published. Publication requires owner authorization._

## Inspiration
MSPs and internal IT teams get floods of calls for the same few problems: VPN,
Outlook, printers, "is the system down?". Generic AI receptionists can't
*do* anything, and letting an LLM loose on customer data is a security incident
waiting to happen. We wanted an AI service desk agent that can act, and that is
safe by construction.

## What it does
A caller dials a support number powered by **Twilio ConversationRelay**. Owl,
the AI agent:
- tells the caller it's an AI, recognizes them by caller ID, and verifies them
  with a one-time code emailed to their registered address (read aloud or typed
  on the keypad),
- searches **approved** knowledge for troubleshooting steps and never invents
  procedures,
- checks their own device health and monitoring alerts,
- creates tickets after the caller confirms, reads the reference back, and
  reports ticket status,
- for critical incidents, evaluates a **deterministic escalation policy** and
  transfers live to the on-call technician, falling back to an urgent callback,
- writes a structured summary for the technician.

## How we built it
- **Twilio ConversationRelay** for low-latency STT/TTS over WebSocket. We stream
  Claude's tokens straight into `text` messages, and handle `interrupt` to
  cancel generation and record what the caller actually heard.
- **Rust (Axum, Tokio, SQLx)** modular monolith, **PostgreSQL** with forced
  row-level security per tenant, **pgvector** for knowledge.
- **Anthropic Claude** via the Messages API with streaming tool use.
- A **policy engine** between the model and every tool. The model proposes; the
  server decides.
- **React + TypeScript + Tailwind** admin console.

## Challenges
- Making interruptions feel natural while keeping conversation history truthful.
- Keeping verification codes away from the model entirely.
- Securing a public phone number: signature-validated webhooks and WebSockets,
  per-caller rate limits, spend limits.

## Accomplishments
Two end-to-end vertical slices run over real HTTP and WebSocket in CI with mock
providers. Over 100 Rust tests, including database tests proving that tenants
can't read or write each other's data even with forged IDs.

## What's next
See [ROADMAP](../../ROADMAP.md): more PSA/RMM integrations (SuperOps first, once
API access is verified), SIP/Asterisk, OIDC/SAML, and hosted SystemOwl.

## Honest status
Mocked or synthetic items are labeled as such (see
[requirements-checklist.md](requirements-checklist.md)). Device and alert data
in the demo is **synthetic**. The SuperOps integration is **not functional
yet**.
