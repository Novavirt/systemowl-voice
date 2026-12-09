# ADR 0001 — Overall architecture

- Status: Accepted
- Date: 2026-12-09
- Deciders: Novavirt Inc. engineering

## Context

SystemOwl Voice is a multi-tenant AI voice service desk for MSPs and internal IT
departments. It must be a working Twilio Voice AI Hackathon entry (deadline
2027-01-25 20:00 ET), but it also has to hold up as a commercial product. That
means real tenant isolation, a vendor-neutral provider layer, and safe AI tool
execution.

## Decision

### Modular monolith, one Cargo workspace

One deployable binary (`systemowl-voice`) built from a few crates with explicit
boundaries. The suggested 11-crate layout was consolidated, because crates that
are too small only add compile and refactoring friction:

| Crate | Path | Responsibility |
|---|---|---|
| `systemowl-domain` | `crates/domain` | Pure types and logic with no I/O: tenancy IDs, verification levels, roles and permissions, business-hours evaluation (jiff, IANA zones, DST), escalation policy evaluation, provider **traits** (AI, ticketing/PSA, RMM, knowledge, notifier), redaction. Absorbs the proposed `common`, `policies`, and the trait half of `integrations`. |
| `systemowl-database` | `crates/database` | SQLx/PostgreSQL pool, tenant-scoped transactions (RLS), repositories, secret encryption (AES-256-GCM). |
| `systemowl-orchestration` | `crates/orchestration` | Real-time conversation engine, tool registry, deterministic tool policy engine, prompt construction, interruption and cancellation. Depends only on `domain` traits, so it is fully unit-testable with mocks. Absorbs the proposed `voice` and `knowledge` orchestration. |
| `systemowl-server` | `crates/server` | Axum HTTP and WebSocket server, authentication (Argon2id, sessions), authorization extractors, admin REST API, OpenAPI, Twilio webhooks, wiring. Absorbs the proposed `authentication` and `authorization` crates. |
| `systemowl-telephony-twilio` | `providers/telephony/twilio` | ConversationRelay message types, TwiML generation, request signature validation. |
| `systemowl-telephony-mock` | `providers/telephony/mock` | Scripted ConversationRelay client for tests and local demos (no Twilio charges). |
| `systemowl-ai-anthropic` | `providers/ai/anthropic` | Claude Messages API (raw HTTP plus SSE streaming, tool use). |
| `systemowl-ai-mock` | `providers/ai/mock` | Deterministic scripted AI provider. |
| `systemowl-integrations-local` | `providers/integrations/local` | Local ticketing (PSA) and synthetic demo RMM, backed by PostgreSQL. |
| `systemowl-integrations-superops` | `providers/integrations/superops` | SuperOps adapter. Blocked until API access is verified (see `docs/external-apis.md`). |

The OpenAI provider is deferred until the Anthropic provider is complete end to
end (spec §9).

### Tenancy and isolation

- Hierarchy: platform → organization → customer → site → contact / managed device.
- Every tenant-owned table has `organization_id`. Postgres **row-level security**
  is enabled **and forced** on those tables, with this policy:
  `organization_id = current_setting('app.org_id')::uuid`.
- The application only ever touches tenant tables inside a transaction opened by
  `Db::tenant_tx(org_id)`, which runs `set_config('app.org_id', …, true)`. The
  setting is transaction-local, so it never leaks across pooled connections.
- Privileged cross-tenant lookups (mapping an inbound phone number to its
  organization, background retention jobs) use `Db::system_tx(reason)`, which
  sets `app.privileged = on`, and every call site is reviewed. No setting at all
  means zero visible rows (fail closed).
- The org ID always comes from the authenticated session's membership or from
  server-side telephone-number configuration. It never comes from request bodies
  or from the model.

### Authorization of AI tools

The model proposes and the server decides. Each tool call goes through:

1. schema validation of model input,
2. `ToolPolicy` checks: whether the agent allows the tool, the caller's
   verification level, rate limits, and whether caller confirmation is required,
3. resolution of identifiers **from the call context, never from model input**
   (`customer_id` and `contact_id` come from the verified caller record),
4. execution with a timeout,
5. an audit row in `tool_executions`.

Unauthorized and not-found look identical to the model ("no matching record
available to you").

### Telephony

The first provider is Twilio ConversationRelay. Twilio handles STT and TTS; our
WebSocket receives `setup`, `prompt`, `interrupt`, `dtmf`, and `error`, and
streams `text` tokens back. Signatures are validated against a configured public
base URL, so TLS termination and reverse proxies don't change the canonical URL.
Phone number → (org, agent) mapping lives in `telephone_numbers`.

### AI providers

A provider-neutral `AiProvider` trait streams `AiEvent`s (text deltas, tool
calls, usage, stop) and supports cancellation through `CancellationToken`. The
orchestrator owns conversation state and tool loops. Providers only translate
wire formats. Credentials are stored encrypted per organization (BYOK) or come
from platform environment configuration.

### Persistence choices

- PostgreSQL 17 with pgvector. UUIDv7 primary keys. All timestamps `timestamptz`
  (UTC).
- Redis is optional in v0.1.0: rate limiting uses Redis when `REDIS_URL` is set,
  otherwise an in-process limiter. A single-VPS deployment works either way.
- Migrations are plain SQL in `migrations/`, applied by `sqlx::migrate!` on
  startup (configurable).

### Frontend

React + TypeScript + Vite + Tailwind + shadcn/ui-style components, with TanStack
Query, React Router, and Zod. It's served as static files by the backend in
production (one origin, so cookie sessions work with `SameSite=Strict` and no
CORS), or by Vite with a proxy in development.

## Consequences

- One binary and one database keep the VPS deployment simple.
- Using RLS everywhere costs a transaction per request. That's acceptable at
  this scale.
- Provider traits in `domain` let orchestration tests run without the network.
- Splitting crates further later (e.g. a knowledge service) is mechanical,
  because the boundaries already sit at crate level.
