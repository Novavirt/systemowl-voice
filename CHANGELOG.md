# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
SemVer.

## [Unreleased] — 0.1.0

### Container images (2026-12-25)
- CI publishes multi-platform (`linux/amd64`, `linux/arm64`) images to
  `ghcr.io/novavirt/systemowl-voice` (backend) and
  `ghcr.io/novavirt/systemowl-voice-web` (frontend), built from the existing
  `Dockerfile` targets on native runners. Pushes to `main` publish `main` and
  `sha-*` tags. Release tags `vX.Y.Z` publish semantic version tags and `latest`
  (not for pre-releases).
- Publishing runs only after every CI job passes, only for pushes to `main`
  and release tags in this repository (never pull requests), with per-job
  `GITHUB_TOKEN` permissions. Actions in the publish jobs are pinned to
  commit SHAs.
- Images carry BuildKit SBOM and SLSA provenance (`mode=max`) attestations, and
  each multi-platform tag gets a signed GitHub build-provenance attestation
  (`gh attestation verify`).
- New `docker-compose.prebuilt.yml` override to deploy the published images.
  The source-based `docker compose up -d --build` workflow is unchanged.
- README: deployment, configuration, upgrade, and image-verification
  instructions.
- Fixed: the CI `security` job failed on pushes to `main` because
  `rustsec/audit-check` needs `checks: write`. It now runs `cargo audit`
  directly with the read-only token.

### Privacy and usage (review 2, 2026-12-10)
Details: `docs/security-model.md#review-2-findings-2026-12-10-and-fixes` (F17–F25). Each item has a regression test.
- A transcript opt-out now suppresses conversation-derived summaries. Only a
  metadata-only summary is stored, and no AI summarization request is made
  (F17).
- New independent org settings: `store_ai_summaries` and
  `attach_summaries_to_tickets`, separate from `store_transcripts`. Both are
  exposed in Settings (F18).
- Opt-out persistence is retried and logged, re-applied at call end, and
  purged by the retention job. It no longer fails silently (F19).
- Database triggers enforce transcript consent: refused inserts, deletion on
  opt-out, and an opt-out that can't be reverted (F20).
- Daily org limits are re-checked before every AI request mid-call and fail
  closed. Exhaustion hands the caller to a human or a callback (F21).
  Published agents need a finite per-call token budget (F22).
- Platform-wide limits for the hosted demo: `PLATFORM_MAX_CONCURRENT_CALLS`,
  `PLATFORM_DAILY_AI_TOKENS`, `PLATFORM_DAILY_SPEND_USD` (F23).
- Post-call summarization usage is recorded and included in call totals (F24).
- Verified that provider error details never reach callers (F25).
- Per-turn latency instrumentation (`turn_metrics` call events, a latency card
  on the call detail page, SQL for p50/p95) for the live test.
- `systemowl-voice add-demo-contact`: register judges in the synthetic demo
  tenant only.
- Migration `0003_privacy_usage.sql`.
- `docs/hackathon/requirements-checklist.md` updated with the official rules
  as confirmed by the project owner.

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
