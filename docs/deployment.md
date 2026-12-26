# Deployment

SystemOwl Voice runs on a single modest VPS: 2 vCPU and 4 GB of RAM is plenty
for the hackathon. Nothing depends on a Novavirt-hosted control plane.

## 1. Prepare
```bash
git clone <your fork> systemowl-voice && cd systemowl-voice
cp .env.example .env
docker run --rm ghcr.io/novavirt/systemowl-voice:0.1.0 gen-key   # or: openssl rand -base64 32
# Edit .env: PUBLIC_BASE_URL, passwords, SYSTEMOWL_MASTER_KEYS, SYSTEMOWL_VERIFICATION_PEPPER,
# ANTHROPIC_API_KEY, TWILIO_AUTH_TOKEN, SMTP_URL, EMAIL_FROM
```

Secrets: keep `.env` at mode `600`, readable only by the deploy user, and out
of version control. Use URL-safe random values for database passwords (e.g.
`openssl rand -hex 24`), because they are embedded in `DATABASE_URL`.

## 2. Start
Two equivalent options use the same hardened `docker-compose.yml`:

```bash
# Prebuilt multi-platform images from ghcr.io (set SYSTEMOWL_VERSION in .env):
docker compose -f docker-compose.yml -f docker-compose.prebuilt.yml up -d
# ...or build from source:
docker compose up -d --build
```
The README covers image tags, provenance verification, and the
`COMPOSE_FILE` shortcut ([Deployment (Docker)](../README.md#deployment-docker)).

```bash
docker compose exec app systemowl-voice create-user admin@example.com "Admin"   # needs SYSTEMOWL_NEW_PASSWORD:
#   docker compose exec -e SYSTEMOWL_NEW_PASSWORD='…' app systemowl-voice create-user admin@example.com "Admin"
```
The default deployment creates **no** accounts and **no** demo data. Self-service
registration can be disabled with `ALLOW_REGISTRATION=false`.

Optional demo tenant: `docker compose exec app systemowl-voice seed-demo`. Then
add yourself with `create-user … --demo-member`.

Container hardening (already in `docker-compose.yml`): read-only root
filesystems with small tmpfs mounts, `no-new-privileges`, `cap_drop: ALL`,
memory, CPU, and PID limits, health checks on every service, rotated JSON
logs, Redis password-protected and unpublished, Postgres unpublished, and the
web container published on `127.0.0.1` only.

## 3. TLS and reverse proxy

**Built-in option:** set `SYSTEMOWL_DOMAIN` and `ACME_EMAIL` in `.env`, then
run `docker compose --profile tls up -d`. Caddy obtains certificates and
proxies to the web container, with WebSockets supported.
Twilio requires HTTPS for webhooks and WSS for ConversationRelay. The `web`
container listens on `127.0.0.1:8081` and proxies `/api`, `/twilio` (WebSocket
upgrades included), `/healthz`, and `/readyz` to the backend.

Caddy (automatic Let's Encrypt), from `deploy/caddy/Caddyfile`:
```
voice.example.com {
    reverse_proxy 127.0.0.1:8081
}
```
nginx or Traefik work the same way. Pass WebSocket upgrade headers and use long
read timeouts (`proxy_read_timeout 3600s`).

**Canonical URLs:** signatures are validated against `PUBLIC_BASE_URL`, not
the `Host` header. It must match exactly what Twilio calls, including scheme,
host, and any non-default port.

## Twilio setup
1. Buy a voice-capable number (Console → Phone Numbers).
2. Under **Voice configuration**:
   - *A call comes in*: Webhook, `POST https://voice.example.com/twilio/voice`
   - *Call status changes*: `POST https://voice.example.com/twilio/status`
3. Make sure ConversationRelay is available on your account and accept any
   required AI/ML feature terms in the Console.
4. In SystemOwl Voice, go to **Phone Numbers → Add**, enter the number in E.164,
   and assign a published agent.
5. Either set `TWILIO_AUTH_TOKEN` (platform-wide) or add **Integrations →
   Telephony → Twilio** with the account's auth token for that organization.
   Set the number's provider config if you use subaccounts.
6. Call the number. The call appears in **Calls** with transcript, tool
   executions, and events.

## Backups
`docker compose --profile backup run --rm backup` writes a compressed
`pg_dump` to `./backups/` (mode 600). Schedule it with cron, copy dumps
off-host, and test restores regularly (see
[database.md](database.md#backup-and-restore)). Back up `.env` (master keys)
separately.

## Health checks
- `GET /healthz`: liveness (process up).
- `GET /readyz`: readiness (database reachable). Used by the Docker
  `HEALTHCHECK`.

## Configuration reference
Every variable is documented in [`.env.example`](../.env.example). In
production, `SYSTEMOWL_ENV=production` enforces:
- an HTTPS `PUBLIC_BASE_URL`,
- that `SYSTEMOWL_MASTER_KEYS` and `SYSTEMOWL_VERIFICATION_PEPPER` are set,
- that signature validation is enabled,
- a database role without SUPERUSER or BYPASSRLS.

## Upgrades
Take a backup first (`docker compose --profile backup run --rm backup`, see
[database.md](database.md#backup-and-restore)). Migrations apply on startup and
are forward-only.
- Prebuilt images: check out the new release tag, set `SYSTEMOWL_VERSION`, then
  `docker compose -f docker-compose.yml -f docker-compose.prebuilt.yml pull` and `... up -d`.
- From source: `git pull` (or check out the tag), then `docker compose up -d --build`.

## Releasing (maintainers)
Images are built and published by `.github/workflows/ci.yml` after all CI jobs
pass:
- every push to `main` publishes `main`, `sha-<short>`, and `sha-<long>`;
- a tag `vX.Y.Z` publishes `X.Y.Z`, `X.Y`, `X` (from 1.0 on), and `latest`;
- a pre-release tag `vX.Y.Z-rc.N` publishes only its own version and SHA tags.

To release:
1. Set `version` under `[workspace.package]` in `Cargo.toml` and move the
   CHANGELOG entries under the new version. Merge to `main`.
2. `git tag -a vX.Y.Z -m "vX.Y.Z" && git push origin vX.Y.Z`. The publish
   jobs refuse a tag that doesn't match the Cargo version.

The arm64 images build on GitHub's native `ubuntu-24.04-arm` runners, which are
free for public repositories. The first publish creates both GHCR packages.
An organization owner must then set each package's visibility to **Public**
(Package settings → Danger Zone) if it isn't already, so that anonymous
`docker pull` works.

## Future hosted domain
Nothing is hardcoded. A future `voice.systemowl.com` deployment only needs
`PUBLIC_BASE_URL=https://voice.systemowl.com`.
