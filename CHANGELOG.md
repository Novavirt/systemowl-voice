# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
SemVer.

## [Unreleased] — 0.1.0

### Security (production-hardening review, 2026-12-09)
Each item has a regression test. Details: `docs/security-model.md#review-findings-2026-12-09-and-fixes`.
- The platform Anthropic key is no longer sent to organization-configured
  endpoints. Custom endpoints require an org-owned key (F1).
- The AI HTTP client no longer follows redirects (it would have forwarded
  `x-api-key`) and is HTTPS-only (F2).
- Custom endpoints now require the operator allowlist
  (`OUTBOUND_ENDPOINT_ALLOWLIST`, empty by default), all-public DNS answers,
  and IP pinning against DNS rebinding (F3).
- Call admission is atomic under a per-org advisory lock, so concurrent
  webhooks can no longer exceed the concurrency or per-caller limits (F4).
  Limit-query failures now fail closed (F5).
- One ConversationRelay connection per call (atomic claim, 10-minute window).
  Duplicate, replayed, and stale sockets are refused (F6). Terminal call
  states are immutable. Duplicate status callbacks record usage once. Replayed
  `connect-action` callbacks don't dial (F7). Webhook retries never reopen
  connected calls (F8).
- Verification codes spoken inside longer sentences (including
  "double"/"triple" and hyphenated forms) are intercepted, and code-length digit
  runs are scrubbed after a code is issued (F9).
- Calls use the agent version recorded at admission (F10). Uniform 403 for
  unknown call IDs (F11). Agent settings can't reference other tenants'
  objects (F12). Verification challenges are serialized per contact (F13).
- Transcription notice in the greeting, a voice opt-out that deletes and
  blocks transcript storage, and recording kept disabled by a DB constraint
  (F14).
- The Postgres init script no longer interpolates the password into SQL (F15).
- Hardened Compose: read-only root filesystems, `no-new-privileges`, dropped
  capabilities, memory, CPU, and PID limits, Redis password, unprivileged
  nginx, health checks on every service, log rotation, an optional Caddy TLS
  profile, and an on-demand backup profile (F16).

### Added (hardening)
- `docs/live-smoke-test-checklist.md`: live Twilio and Anthropic test plan (not yet executed).
- Migration `0002_hardening.sql`.

### Added
- Rust modular monolith: domain, database (forced RLS), orchestration, server.
- Twilio ConversationRelay telephony: signed webhooks and WebSockets, TwiML,
  streaming, interruption, DTMF, transfer with failover and callback fallback.
- Anthropic Claude provider (streaming SSE, tool use, thinking-block
  preservation) and a deterministic mock provider.
- Policy-enforced tool registry (16 tools) with verification levels,
  confirmation, idempotency, and audit.
- Email one-time-code caller verification that never reaches the model or the
  transcript.
- Local ticketing, demo RMM (synthetic), knowledge base with versioning and
  full-text search.
- Business hours (IANA, DST, holidays, closures) and a deterministic escalation
  engine.
- Auth: registration, Argon2id, sessions + CSRF, email verification, password
  reset, invitations, RBAC, audited platform-admin grants.
- React admin UI covering every section in the spec, in light and dark themes.
- Usage tracking with estimated costs and abuse limits. Audit logs. Retention
  job.
- Docker Compose deployment, CI workflows, documentation, hackathon materials.
