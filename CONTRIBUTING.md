# Contributing

Thanks for helping build SystemOwl Voice!

1. Read `CLAUDE.md` (conventions) and `docs/adr/0001-architecture.md`.
2. Start the dev dependencies: `docker compose -f docker-compose.dev.yml up -d`.
3. Before opening a PR:
   ```bash
   cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
   TEST_DATABASE_URL=postgres://systemowl_app:systemowl_app_dev_password@127.0.0.1:55432/systemowl_test cargo test --workspace
   cd apps/web && npm run typecheck && npm run lint && npm test && npm run build
   ```
4. Every new tenant table needs `organization_id`, composite foreign keys, and
   an entry in the RLS list in its migration, plus a test that another tenant
   can't read it.
5. New AI tools need a typed schema with `additionalProperties: false`, a
   verification level, a timeout, defined errors, and tests in
   `crates/orchestration/tests`.
6. Never add a fake success path for an external integration.
7. Update `docs/implementation-checklist.md` and `CHANGELOG.md`.

By contributing you agree that your contributions are licensed under the MIT
License.
