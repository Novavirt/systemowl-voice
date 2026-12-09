# Architecture

```mermaid
flowchart LR
    caller([Caller]) -- PSTN --> twilio[Twilio Voice<br/>ConversationRelay<br/>STT / TTS]
    twilio -- "POST /twilio/voice (signed)" --> api
    twilio <-- "WSS /twilio/relay (signed)<br/>prompt / interrupt / dtmf ⇄ text tokens / end" --> relay
    twilio -- "POST /twilio/connect-action, /dial-action, /status" --> api

    subgraph server["SystemOwl Voice (single Rust binary)"]
        api[Axum HTTP API<br/>auth · RBAC · CSRF · OpenAPI]
        relay[Relay session]
        engine[Conversation engine<br/>streaming · cancellation · interruption]
        policy[Tool policy engine<br/>schema · verification · confirmation · idempotency · audit]
        esc[Escalation & business hours<br/>deterministic]
        relay --> engine --> policy
        policy --> esc
    end

    engine <-- "SSE stream, tools" --> claude[(Anthropic Claude)]
    policy --> tickets[Local ticketing]
    policy --> rmm[Demo RMM<br/>synthetic, disclosed]
    policy --> kb[Knowledge<br/>FTS + pgvector]
    policy --> mail[SMTP<br/>verification codes]
    api --> db
    tickets --> db
    rmm --> db
    kb --> db
    db[(PostgreSQL 17<br/>forced row-level security<br/>per tenant)]
    admin([MSP / IT admin]) -- HTTPS --> web[React admin UI] --> api
```

## Call lifecycle
1. **Webhook.** Validate `X-Twilio-Signature` against `PUBLIC_BASE_URL`. Route
   the dialed number to its org and published agent (trusted mapping). Enforce
   limits. Create `call_sessions`. Return `<Connect action><ConversationRelay>`
   with a greeting that always discloses the AI.
2. **WebSocket.** Validate the signature again and bind `setup.callSid` to the
   session. Identify the caller from caller ID (*Recognized* only). Start the
   engine.
3. **Turns.** Each final `prompt` cancels any in-flight response and starts a
   model stream. Text deltas are forwarded immediately as `text` tokens.
   `interrupt` cancels and records the delivered text. Tool calls go through the
   policy engine; results return to the model as data.
4. **Verification.** `verify_caller` emails a code to the *registered* address.
   Spoken or keypad codes are checked by the engine and never shown to the
   model.
5. **Escalation.** `evaluate_escalation` applies deterministic rules.
   `transfer_to_technician` stores the decision and sends `end`. The
   `<Connect action>` handler dials destinations from stored state, fails over,
   and falls back to an urgent callback.
6. **Completion.** Write the summary (AI, with a deterministic fallback),
   attach it to tickets, record usage, and set transcript retention.

## Isolation model
See [`../security-model.md`](../security-model.md) and [`../database.md`](../database.md).
