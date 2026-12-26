# Implementation checklist: v0.1.0

Legend:
- ✅ **Tested**: implemented and covered by automated tests.
- 🟢 **Implemented**: works, but has limited or only manual verification.
- 🟡 **Partial**: works with the limitations noted.
- ⛔ **Blocked**: needs credentials or documentation we don't have.
- ⏭ **Deferred**: intentionally out of scope for v0.1.0.

Last updated: 2026-12-10 (review 2: privacy and usage). Live-integration test plan: [`live-smoke-test-checklist.md`](live-smoke-test-checklist.md), **not yet executed**.

## Vertical slices
| Item | Status | Evidence |
|---|---|---|
| Slice 1: incoming call → ConversationRelay WS → AI → streamed speech → completed session | ✅ | `crates/server/tests/slices.rs::slice_1_*` (real HTTP and WS, mock AI) |
| Slice 2: caller ID → authorized tool → local ticket → spoken confirmation | ✅ | `slices.rs::slice_2_*` |
| Live Twilio call with a real number | ⏳ Not yet run | The protocol follows the official docs, and a simulated call through the call simulator works. A live call has **not** been made yet because no Twilio credentials were available during development. |
| Live Claude conversation | ⏳ Not yet run | Wire format unit-tested. The live smoke test is opt-in (`live_streaming_smoke`) and hasn't been run, since no key was provided. |

## Platform
| Area | Status | Notes |
|---|---|---|
| Cargo workspace, modular monolith | ✅ | ADR 0001 |
| PostgreSQL schema (44 tables) + migrations | ✅ | `0001_initial.sql`, `0002_hardening.sql` (transcript consent, recording constraint, terminal-state trigger, relay claim) |
| Tenant isolation: forced RLS, composite FKs, fail-closed | ✅ | `crates/database/tests/tenancy.rs` |
| Privileged paths (`system_tx`) reviewed and logged | 🟢 | Inbound routing, relay auth, Twilio callbacks, retention |
| Refuse to start in production if the DB role bypasses RLS | 🟢 | `main.rs` |
| Health and readiness endpoints | ✅ | `/healthz`, `/readyz` |
| OpenAPI document | ✅ | `/api/openapi.json`. Schemas derived, operations listed and tested for ref integrity |
| Structured JSON logging | 🟢 | `LOG_JSON` |
| Docker image + Compose (backend, frontend, Postgres/pgvector, Redis) | 🟢 | Hardened (read-only rootfs, dropped caps, limits, health checks, Redis auth, unprivileged nginx, TLS and backup profiles). Smoke-tested locally. Not yet run on a VPS |
| CI (fmt, clippy, tests with Postgres, web checks, audits, docker) | 🟢 | `.github/workflows/ci.yml`. Runs on GitHub. The `security` job failed on every push to `main` because `rustsec/audit-check` couldn't create a check run with the read-only token; it now runs `cargo audit` directly (2026-12-25) |
| Image publishing (GHCR, amd64 + arm64, SBOM, provenance) | 🟡 | `images` and `publish` jobs in `ci.yml`, gated on all CI jobs, pushes to `main` and `v*` tags only. Validated locally with actionlint, `docker compose config`, and an amd64 build with SBOM and provenance. **Not yet run on GitHub**: the first run happens when this merges to `main`, and the packages then need to be set public |
| Prebuilt-image Compose deployment | 🟢 | `docker-compose.prebuilt.yml` (override). Config validated; not yet pulled from GHCR because no image is published yet |

## Authentication and authorization
| Item | Status | Notes |
|---|---|---|
| Registration and organization onboarding | ✅ | `tests/api.rs` |
| Email/password login, Argon2id | ✅ | |
| Sessions (hashed tokens, HttpOnly, SameSite=Strict), CSRF header | ✅ | |
| Email verification, password reset (revokes sessions) | 🟢 | Flows implemented; reset is covered indirectly |
| Invitations (single use, email-bound) | ✅ | |
| RBAC with 6 roles | ✅ | Domain unit tests + API test |
| Session listing and revocation | 🟢 | |
| Auth rate limiting and lockout | ✅ | In-process limiter + DB lockout after 10 failures |
| Platform admin break-glass grants (audited, expiring, read-only) | 🟢 | API only, no UI |
| OIDC/SAML | ⏭ | Design allows adding identity providers |

## Telephony
| Item | Status | Notes |
|---|---|---|
| Provider capability discovery | 🟢 | `/capabilities` |
| Twilio webhook signature validation (HTTP + WS) | ✅ | Documented test vector, port variants, spoofed-host rejection |
| TwiML generation (escaping) | ✅ | |
| ConversationRelay messages (setup/prompt/interrupt/dtmf/info/error; text/play/sendDigits/end) | ✅ | |
| `setup.callSid` bound to the authenticated webhook | ✅ | |
| Atomic call admission under a per-org lock; fail-closed limits | ✅ | `tests/hardening.rs` |
| Webhook retry idempotency; single-use relay claim; stale-call refusal; terminal-state immutability | ✅ | `tests/hardening.rs` |
| Agent version pinned at admission | 🟢 | `agents::published_version` |
| Multiple Twilio accounts per org (per-number provider config) | 🟢 | Token looked up per number. Not tested with real subaccounts |
| Human transfer (`end` → `<Dial>`), failover across destinations, callback fallback | ✅ | `tests/api.rs::transfer_*` |
| Status callback (final duration, usage) | 🟢 | |
| Session reconnection (`applicationReconnect`) | ⏭ | Not enabled. A dropped socket ends the AI session and the `<Connect action>` fallback applies. Needs engine state handoff |
| Mock telephony (scripted client + interactive simulator) | ✅ | |
| Recording | ⏭ | Disabled by default. Consent workflow not built |
| Outbound calls | ⏭ | Out of scope by spec |

## AI
| Item | Status | Notes |
|---|---|---|
| Provider trait (streaming, tools, usage, cancellation, retries, timeouts, capabilities) | ✅ | |
| Anthropic Claude (raw HTTP + SSE, thinking blocks preserved, server-side refusal fallbacks) | 🟡 | Unit-tested against recorded event shapes; live untested |
| Mock provider | ✅ | |
| Per-org BYOK keys (encrypted) | ✅ | Platform key never sent to custom endpoints |
| Custom endpoints: allowlist, DNS validation, IP pinning, no redirects | ✅ | `outbound.rs`, `tests/hardening.rs`, redirect test |
| OpenAI provider | ⏭ | Deferred per spec ("one provider end to end first") |
| Structured outputs | 🟡 | Summaries use JSON-in-text parsing with deterministic fallback |

## Orchestration and tools
| Item | Status | Notes |
|---|---|---|
| Engine: streaming, cancellation on new utterance, interruption (delivered vs. generated) | ✅ | `crates/orchestration/tests/engine.rs` |
| Bounded history without splitting tool pairs | ✅ | |
| Token budget, max duration, provider-failure fallback | ✅ / 🟢 | Budget and duration are implemented; failover is tested |
| AI disclosure in greeting | ✅ | Auto-prepended if missing |
| All 16 tools | ✅ | Typed schemas, verification levels, timeouts, audit, defined errors |
| Confirmation in a later turn for consequential tools | ✅ | |
| Idempotency (in-call + DB unique keys) | ✅ | |
| Prompt-injection defenses (untrusted wrappers, identifier rejection, policy enforcement) | ✅ | |
| Post-call summaries (AI + deterministic fallback), attached to tickets | ✅ | |

## Caller verification
| Item | Status |
|---|---|
| Caller ID → Recognized only | ✅ |
| Email OTP to the *registered* address; hashed, expiring, attempt-limited, single use | ✅ |
| Spoken or keypad codes intercepted before the model, including codes inside sentences; post-issue digit scrubbing; redacted transcript | ✅ |
| Rate limits per contact | ✅ |
| Elevated verification | ⏭ (level reserved) |

## Integrations
| Item | Status | Notes |
|---|---|---|
| Vendor-neutral PSA and RMM traits | ✅ | |
| Local ticketing (statuses, priorities, notes, per-org numbering) | ✅ | |
| Demo RMM (synthetic, disclosed as synthetic) | ✅ | |
| SuperOps PSA/RMM | ⛔ | Settings validated (SSRF-safe). Every data operation returns "not configured" until the GraphQL operations are verified with real access. See `docs/external-apis.md` |
| No silent success on external failure | ✅ | |

## Knowledge
| Item | Status | Notes |
|---|---|---|
| Org-wide and customer-specific knowledge bases | ✅ | |
| Draft/published/archived, versioning | ✅ | |
| Markdown/text authoring and upload (.md/.txt) | 🟢 | PDF/DOCX deferred |
| Keyword search (Postgres FTS with verbose-query fallback) | ✅ | |
| Semantic search (pgvector schema, chunking, query function) | 🟡 | Storage and query exist. No embedding provider is wired yet, so search is keyword-only today |
| Retrieved-article tracking per call | 🟢 | Tracked in call state and tool audit |

## Policies
| Item | Status |
|---|---|
| Business hours: IANA zones, DST, multiple windows, holidays, closures | ✅ |
| Overrides: agent → customer → org | ✅ |
| Escalation engine (deterministic, severity floor, first-match rules) | ✅ |
| Destinations: phone/SIP/queue, availability, failover, callback fallback | ✅ |

## Calls, usage, audit
| Item | Status | Notes |
|---|---|---|
| Call records, events, transcripts (redacted), summaries, tool executions | ✅ | |
| Transcript retention (automatic), deletion, restricted and audited access | 🟢 | Hourly job |
| Transcription notice in greeting; caller voice opt-out (deletes stored lines, blocks new ones) | ✅ | `tests/hardening.rs`, `engine.rs` |
| Consent enforced in the database (insert/delete/sticky triggers) | ✅ | `hardening.rs::transcript_consent_is_enforced_by_the_database` |
| Independent privacy settings: transcripts, AI summaries, ticket summary notes; metadata-only summaries after opt-out | ✅ | `hardening.rs`, `engine.rs` |
| Audio recording | ⏭ | Not implemented. A DB constraint keeps it disabled |
| Usage metrics with estimated costs; limits on concurrency, per-caller rate, daily tokens and spend | ✅ | Enforced at admission **and before every AI request mid-call** (fail closed); exhaustion hands off to a human or callback |
| Platform-wide limits (concurrency, daily tokens, daily spend) for the hosted demo | ✅ | `PLATFORM_*` env vars |
| Post-call summarization counted in usage | ✅ | |
| Per-turn latency instrumentation (`turn_metrics` events, call-detail latency card) | ✅ | Local mock baseline only; live latency not yet measured |
| Judge/tester contacts restricted to the synthetic demo tenant (`add-demo-contact`) | ✅ | |
| Audit logging | ✅ | |

## Admin UI
| Area | Status |
|---|---|
| All 15 navigation sections, light/dark theme, empty/loading/error states | 🟢 |
| Frontend tests (utilities, API client, states) | ✅ (9 tests) |
| Structured escalation-rule editor | 🟡 JSON editor with validation |
| UI for platform grants, sites | ⏭ (API exists) |

## Known security items to review before production
See [`docs/security-model.md`](security-model.md#open-items).

## Last verification run (2026-12-10, local, after review 2)
Database-backed tests ran against PostgreSQL 17 + pgvector as a
non-superuser role (`TEST_DATABASE_URL` set), so none were skipped. The
server suites were run three times with no flaky failures.

| Suite | Result |
|---|---|
| `cargo fmt --check`, `cargo clippy -D warnings` | Clean |
| Rust: 13 test binaries | **143 passed, 0 failed, 1 ignored** (`live_streaming_smoke`, opt-in live Anthropic test, not run) |
| — domain 31 · twilio 10 · anthropic 7 · mock 2 · database unit 7 · tenancy 11 · superops 1 · orchestration unit 5 · engine 26 · server unit 9 · api 7 · hardening 23 · slices 4 | |
| Web: typecheck, lint, build | Clean |
| Web: vitest | 9 passed |
| `npm audit --omit=dev` | 0 vulnerabilities |
| `cargo audit` | Not run locally (not installed); runs in CI |
| Local latency baseline (call simulator → real HTTP/WS → mock AI → PostgreSQL, debug build) | Server-side first token 2–3 ms, turn 2–4 ms (3 turns). **Not representative of Claude or Twilio** |
| Live Twilio and Anthropic | **Not run.** No live call or API request has been made. See `live-smoke-test-checklist.md` |
