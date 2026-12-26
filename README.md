# SystemOwl Voice

**Intelligent conversations. Connected IT support.**

SystemOwl Voice is an open-source, multi-tenant AI voice service desk for managed
service providers (MSPs) and internal IT departments. Callers phone a support
number and talk to an AI agent. The agent can:

- recognize the caller,
- verify them with a one-time email code,
- walk them through *approved* troubleshooting steps,
- check their tickets and devices,
- open tickets,
- escalate critical incidents to an on-call technician under deterministic
  policy.

Authorization, tenant isolation, and escalation are enforced by the server, not
by the model.

Built by Novavirt Inc. FringeIT LLC is the first design partner. Licensed under
MIT.

> Status: **v0.1.0 (pre-release)**, built for the Twilio Voice AI Hackathon
> (Track 1). See [`docs/implementation-checklist.md`](docs/implementation-checklist.md)
> for what is implemented, tested, partial, blocked, or deferred.

## How it works

```
Caller ─PSTN─▶ Twilio ─webhook─▶ /twilio/voice ──TwiML <ConversationRelay>──▶ Twilio
                     ◀──────── WebSocket /twilio/relay (STT text in, streamed tokens out) ───────▶
                                         │
                        ┌────────────────┴────────────────┐
                        │  Orchestration engine (Rust)    │ ◀── Claude (streaming, tools)
                        │  • policy engine for every tool │
                        │  • verification codes bypass AI │
                        │  • interruption / cancellation  │
                        └──────┬──────────────┬───────────┘
                               │              │
                PostgreSQL (RLS per tenant)   Local ticketing · Demo RMM · Knowledge (FTS + pgvector)
```

There's a full diagram in [`docs/hackathon/architecture.md`](docs/hackathon/architecture.md).
The design rationale is in [`docs/adr/0001-architecture.md`](docs/adr/0001-architecture.md).

### Security highlights
- **Tenant isolation in the database.** Row-level security is *forced* on every
  tenant table, and composite foreign keys stop cross-tenant references. The app
  connects as a role that can't bypass RLS, and refuses to start in production
  if it can.
- **The model is never the authority.** Tool inputs are schema-validated. Unknown
  fields such as `customer_id` are rejected, and tenant, customer, and contact
  scope comes only from trusted call state. Consequential actions need caller
  confirmation in a *later* turn, and mutating tools are idempotent.
- **Verification codes never reach the model or the transcript.** Codes go to
  the contact's *registered* email. The engine intercepts spoken or keypad codes
  before the model sees them.
- **Not found and forbidden look the same** to callers and to the model.
- **Signed Twilio webhooks and WebSocket upgrades**, validated against the
  configured public URL, never against request headers.
- **Encrypted credentials** (AES-256-GCM, tenant-bound AAD, versioned keys),
  Argon2id passwords, `HttpOnly`/`SameSite=Strict` sessions with CSRF tokens,
  CSP, an SSRF guard for configurable endpoints, rate limits, and audit logs.
- **Platform admins have no tenant access** except through an explicit,
  time-limited, audited grant.

## Quick start (development)

Requirements: Rust 1.88+, Node 24+, Docker.

```bash
# 1. Dependencies: PostgreSQL 17 + pgvector, Redis, Mailpit (dev email at http://localhost:58025)
docker compose -f docker-compose.dev.yml up -d

# 2. Backend (migrations run automatically)
export DATABASE_URL=postgres://systemowl_app:systemowl_app_dev_password@127.0.0.1:55432/systemowl
export SMTP_URL=smtp://127.0.0.1:51025
export TWILIO_AUTH_TOKEN=local_sim_token        # used to sign simulated calls
# export ANTHROPIC_API_KEY=...                  # optional; without it agents use the mock AI
cargo run -p systemowl-server -- seed-demo       # synthetic FringeIT → Northstar Manufacturing tenant
SYSTEMOWL_NEW_PASSWORD='choose a long passphrase' \
  cargo run -p systemowl-server -- create-user you@example.com "Your Name" --demo-member
cargo run -p systemowl-server                    # http://127.0.0.1:8080

# 3. Frontend
cd apps/web && npm ci && npm run dev             # http://localhost:5173
```

### Talk to the agent without a phone

Register a number for the demo agent in the UI (**Phone Numbers**, e.g.
`+15555550199`), then run:

```bash
TWILIO_AUTH_TOKEN=local_sim_token cargo run -p systemowl-telephony-mock --bin systemowl-call-sim -- \
  --server http://127.0.0.1:8080 --from +15555550100 --to +15555550199
```

The simulator speaks the real ConversationRelay protocol, with signed webhooks
and a signed WebSocket. `+15555550100` is Jane Doe at Northstar Manufacturing in
the demo data. Type `/dtmf 123456` to enter a code from the keypad. The
verification email shows up in Mailpit.

### Real phone calls (Twilio)
See [`docs/deployment.md`](docs/deployment.md#twilio-setup). In short:
1. Deploy behind HTTPS.
2. Set `PUBLIC_BASE_URL`.
3. Point your Twilio number's voice webhook to `POST {PUBLIC_BASE_URL}/twilio/voice`
   and its status callback to `{PUBLIC_BASE_URL}/twilio/status`.
4. Register the number in **Phone Numbers**.

## Deployment (Docker)

A single VPS runs the whole stack with Docker Compose: backend, frontend,
PostgreSQL + pgvector, Redis, plus optional automatic TLS and backups. You can
**build from source** or run **prebuilt images**. Both use the same hardened
`docker-compose.yml`. Details: [`docs/deployment.md`](docs/deployment.md).

### Published images

CI publishes multi-platform images (`linux/amd64`, `linux/arm64`) to GitHub
Container Registry:

| Image | Contents |
|---|---|
| `ghcr.io/novavirt/systemowl-voice` | Backend (`app` target of the `Dockerfile`) |
| `ghcr.io/novavirt/systemowl-voice-web` | Admin UI and reverse proxy (`frontend` target) |

| Tag | Published when | Use for |
|---|---|---|
| `1.2.3`, `1.2`, `1`, `latest` | A stable release tag `v1.2.3` is pushed (`1` only from 1.0 on) | Production. Pin an exact version |
| `1.3.0-rc.1` | A pre-release tag is pushed. It never moves `latest` | Release testing |
| `main` | Every push to `main` | Development builds |
| `sha-<7 chars>`, `sha-<40 chars>` | Every published commit | Pinning an exact build |

Images are published only after the full CI suite passes (Rust, web, security
audit, Docker build). Only pushes to `main` and release tags in this repository
publish. Pull requests, including those from forks, never do. Each image
includes an SBOM and SLSA build provenance, plus a signed GitHub attestation.
Verify an image before deploying it:

```bash
gh attestation verify oci://ghcr.io/novavirt/systemowl-voice:0.1.0 --owner Novavirt
docker buildx imagetools inspect ghcr.io/novavirt/systemowl-voice:0.1.0 --format '{{ json .SBOM }}'
```

### Option A: prebuilt images (recommended for servers)

```bash
# The Compose files and deploy/ configs come from the repository, at the release you run.
git clone --depth 1 --branch v0.1.0 https://github.com/Novavirt/systemowl-voice.git && cd systemowl-voice
cp .env.example .env && chmod 600 .env
# In .env, set every value (see "Configuration" below), and:
#   SYSTEMOWL_VERSION=0.1.0
#   COMPOSE_FILE=docker-compose.yml:docker-compose.prebuilt.yml   # optional: lets plain `docker compose` use the images
docker compose -f docker-compose.yml -f docker-compose.prebuilt.yml pull
docker compose -f docker-compose.yml -f docker-compose.prebuilt.yml up -d     # UI on 127.0.0.1:8081
docker compose -f docker-compose.yml -f docker-compose.prebuilt.yml --profile tls up -d   # + automatic HTTPS (Caddy)
```

`docker-compose.prebuilt.yml` only swaps the `app` and `web` build steps for
the published images. All hardening, health checks, volumes, and profiles come
from `docker-compose.yml`. Set `SYSTEMOWL_IMAGE_REGISTRY` to pull from a mirror.

### Option B: build from source

```bash
cp .env.example .env && chmod 600 .env    # fill in every value
docker compose up -d --build              # builds both images locally from the Dockerfile
```

### Configuration

Every variable is documented in [`.env.example`](.env.example). At minimum:
`PUBLIC_BASE_URL` (your public HTTPS URL), `POSTGRES_PASSWORD`,
`APP_DB_PASSWORD`, `REDIS_PASSWORD` (URL-safe values, e.g. `openssl rand -hex 24`),
`SYSTEMOWL_MASTER_KEYS` and `SYSTEMOWL_VERIFICATION_PEPPER` (generate with
`docker run --rm ghcr.io/novavirt/systemowl-voice:0.1.0 gen-key`),
`TWILIO_AUTH_TOKEN`, `ANTHROPIC_API_KEY`, `SMTP_URL`, and `EMAIL_FROM`. For the
built-in TLS profile, also set `SYSTEMOWL_DOMAIN` and `ACME_EMAIL`. Create the
first admin with
`docker compose exec -e SYSTEMOWL_NEW_PASSWORD='…' app systemowl-voice create-user admin@example.com "Admin"`.

### Upgrades

Database migrations run automatically when the new backend starts. They are
forward-only, so **take a backup first**:

```bash
docker compose --profile backup run --rm backup          # writes ./backups/systemowl-<timestamp>.dump
```

- **Prebuilt images:** read the [CHANGELOG](CHANGELOG.md), then check out the
  new release so the Compose files and configs match it (`git fetch --tags && git checkout v0.2.0`).
  Set `SYSTEMOWL_VERSION=0.2.0` in `.env`, then run
  `docker compose -f docker-compose.yml -f docker-compose.prebuilt.yml pull` and
  `docker compose -f docker-compose.yml -f docker-compose.prebuilt.yml up -d`.
- **From source:** `git pull` (or check out the new tag), then `docker compose up -d --build`.

To roll back, set the previous version and restore the backup taken before
the upgrade if migrations ran (see [`docs/database.md`](docs/database.md#backup-and-restore)).
A floating tag (`latest`, `main`) changes on every `pull`, so pin an exact
version in production.

## Tests

```bash
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings
TEST_DATABASE_URL=postgres://systemowl_app:systemowl_app_dev_password@127.0.0.1:55432/systemowl_test cargo test --workspace
cd apps/web && npm run typecheck && npm run lint && npm test && npm run build
```

Tests use mock providers and never incur third-party charges. Database and
end-to-end tests run against real PostgreSQL as a non-superuser role, so RLS is
actually exercised. Live provider tests are opt-in: set
`SYSTEMOWL_LIVE_TESTS=1` and run `cargo test … -- --ignored`.

## Repository layout

| Path | Contents |
|---|---|
| `crates/domain` | Pure domain types and policies: roles, verification, business hours (DST-aware), escalation, provider traits |
| `crates/database` | SQLx repositories, tenant/system transactions, AES-GCM secrets |
| `crates/orchestration` | Conversation engine, tool registry, policy engine, summaries |
| `crates/server` | Axum server: auth, admin REST API, OpenAPI (`/api/openapi.json`), Twilio endpoints |
| `providers/telephony/{twilio,mock}` | ConversationRelay protocol, TwiML, signatures; scripted client and call simulator |
| `providers/ai/{anthropic,mock}` | Claude (raw HTTP + SSE) and the deterministic mock |
| `providers/integrations/{local,superops}` | Local ticketing and demo RMM; SuperOps adapter (blocked, see docs) |
| `apps/web` | React + TypeScript + Vite + Tailwind admin UI |
| `migrations` | PostgreSQL schema |
| `docs` | ADRs, checklist, deployment, security model, hackathon material |

## Documentation
- [Implementation checklist](docs/implementation-checklist.md) · [MVP scope](docs/mvp-scope.md)
- [Deployment and configuration](docs/deployment.md) · [Database and tenancy](docs/database.md)
- [Security model](docs/security-model.md) · [External APIs and credentials](docs/external-apis.md)
- [Hackathon submission](docs/hackathon/submission.md) · [Judge testing](docs/hackathon/judge-testing.md)
- [ROADMAP](ROADMAP.md) · [CHANGELOG](CHANGELOG.md) · [SECURITY](SECURITY.md) · [CONTRIBUTING](CONTRIBUTING.md)

## License
MIT © Novavirt Inc. SystemOwl Voice does not claim ownership of `systemowl.com`.
Base URLs are fully configurable.
