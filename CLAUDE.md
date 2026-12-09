# CLAUDE.md: SystemOwl Voice development conventions

SystemOwl Voice is a multi-tenant AI voice service desk (Rust + Axum backend,
React frontend, Twilio ConversationRelay). Read `docs/adr/0001-architecture.md`
first. The implementation status lives in `docs/implementation-checklist.md`.
Keep that file accurate whenever a feature changes state.

## Layout

- `crates/domain`: pure types, traits, policy logic. **No I/O, no sqlx, no reqwest.**
- `crates/database`: all SQL. Tenant tables are reached only through `Db::tenant_tx(org)`.
  `Db::system_tx(reason)` is for reviewed privileged paths only.
- `crates/orchestration`: conversation engine and tool registry. Depends on traits only.
- `crates/server`: Axum app, auth, admin API, Twilio endpoints, wiring (`AppState`).
- `providers/*`: one crate per vendor adapter. Mocks live beside the real providers.
- `apps/web`: React admin UI.
- `migrations/`: numbered SQL migrations. Never edit an applied migration; add a new one.

## Commands

```bash
docker compose -f docker-compose.dev.yml up -d   # postgres (pgvector) + redis + mailpit
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                           # DB tests run when TEST_DATABASE_URL is set
cd apps/web && npm ci && npm run typecheck && npm run lint && npm test && npm run build
```

## Rules

1. **Tenant identity comes from the server.** It comes from session membership
   or telephone-number configuration, never from request bodies, URLs chosen by
   callers, or model output. Path org IDs are checked against membership.
2. **The model is never the authority.** Every tool goes through
   `orchestration::policy`. Identifiers such as customer, contact, and ticket
   scope come from `CallContext`, not tool input.
3. **Not found and forbidden look the same** to callers and to the model.
4. **Secrets never reach logs, transcripts, the model, or the frontend.** Use
   `domain::redact`, and wrap secrets in `secrecy`-style newtypes (`Secret<T>`)
   that don't implement `Debug` output. Verification codes are hashed at rest
   and redacted from transcripts.
5. **Never report success that a tool didn't confirm.** External integration
   failures return errors and are never faked.
6. **Mutating tools take an idempotency key** derived from `(call_session_id, tool, normalized input)`.
7. Use `sqlx::query` / `query_as` with `FromRow` (runtime-checked). No compile-time
   `query!` macros, so builds work without a database.
8. Timestamps are `timestamptz` / `chrono::DateTime<Utc>`. Business-hours logic
   uses `jiff` with IANA zones.
9. Tests use mock providers. Live provider tests are opt-in via
   `SYSTEMOWL_LIVE_TESTS=1` plus credentials.
10. Don't add Kubernetes, microservices, or new infrastructure without an ADR.
11. Don't commit secrets, deploy infrastructure, or publish anything without
    explicit authorization.

## Style

- `thiserror` for library errors, `anyhow` only in binaries and tests.
- `tracing` with structured fields. Never `println!` in library code.
- Keep handlers thin. Business logic belongs in domain or orchestration.
