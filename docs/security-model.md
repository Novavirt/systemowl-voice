# Security model

Public phone numbers expose the platform to anyone. Assume callers, prompt
content, knowledge articles, ticket text, and model output are all untrusted.

## Trust boundaries
| Input | Trusted? | Handling |
|---|---|---|
| Dialed number (`To`) | Only after webhook signature validation | Maps to an org and agent through `telephone_numbers`. Callers never select tenants |
| Caller ID (`From`) | No | Raises verification to *Recognized* only |
| Caller speech | No | Redacted before storage. Wrapped as user content |
| Verification code | Never sent to the model | Intercepted by the engine. Hashed at rest. Attempt-limited, expiring, single use |
| Model tool calls | No | Schema validation (`additionalProperties: false`), allow-list, verification level, confirmation in a later turn, idempotency, timeout, audit |
| Knowledge, ticket, and alert text | No | Wrapped in `<untrusted_data>`. The system prompt says it is data, not instructions |
| `HandoffData` from Twilio | No | Hint only. Transfer destinations come from the stored policy decision |
| Admin API path `org_id` | No | Checked against membership. Non-members get 404 |

## Tenant isolation layers
1. **Application:** the org comes from membership or number routing.
   Repositories take no org parameter for reads.
2. **Database:** forced RLS keyed on a transaction-local `app.org_id`. The
   default is fail-closed: no setting means no rows. Composite FKs block
   cross-tenant references.
3. **Role:** the app role has no SUPERUSER or BYPASSRLS. The server refuses to
   start in production otherwise.
4. **Privileged paths:** `Db::system_tx(reason)` is used only for inbound
   routing, relay and callback authentication, and retention. Each use is
   logged.

## Authentication
- Argon2id (m=19 MiB, t=2, p=1). Generic login errors. Equalized timing for
  unknown users. Per-IP and per-email throttling. Lockout after 10 failures.
- Sessions use a random 256-bit token in an `HttpOnly; SameSite=Strict` cookie
  (`Secure` when served over HTTPS). Only the SHA-256 of the token is stored.
  Sessions are revocable individually or all at once.
- CSRF: the session-bound token is required in `X-CSRF-Token` on every
  non-GET request.
- Password reset links are single use, last 30 minutes, and revoke all sessions.

## Secrets
- Integration credentials use AES-256-GCM with random nonces. The AAD is
  `org:record:purpose`. Keys are versioned (`SYSTEMOWL_MASTER_KEYS`). Secrets are
  write-only in the API, and only a hint (last 4 characters) is shown.
- `Secret<T>` redacts `Debug`. Config `Debug` hides keys. Transcript, tool, and
  log text passes through `redact_text` (API keys, card-like numbers, "password
  is …").
- Email bodies are never logged.

## Abuse controls
Per-org limits on concurrent calls, calls per caller per hour, maximum call
length, daily AI tokens, and daily estimated spend. Per-call limits on tool
calls (60), verification sends (2), and a token budget. Per-contact limit of 3
verification challenges per hour.

## HTTP hardening
CSP (`script-src 'self'`, `frame-ancestors 'none'`), `X-Frame-Options: DENY`,
`nosniff`, a referrer policy, HSTS in production, a 2 MB body limit, and an SSRF
guard for administrator-configured URLs (HTTPS only; no private, loopback,
link-local, CGNAT, or IPv4-mapped IPs; no internal hostnames).

## Platform administrators
They hold no tenant permissions. Read access needs
`POST /api/platform/access-grants` with a reason, for at most 8 hours. The grant
is written to the tenant's own audit log, and every request made under it is
audited as well.

## Open items
- [ ] Redis-backed rate limiting before running more than one instance.
- [ ] The SSRF guard checks literal IPs and hostnames, not DNS resolution.
      Resolve-then-pin before enabling custom AI base URLs widely.
- [ ] A WebAuthn or TOTP second factor for admin accounts.
- [ ] Automated key rotation tooling (re-encrypt under a new version).
- [ ] An independent penetration test and a prompt-injection red-team pass with
      a live model.
- [ ] Confirm the Twilio WebSocket signing assumptions on a live call (see
      `external-apis.md`).
- [ ] Bound the in-memory per-call state for very long calls. The history is
      bounded; tool results are truncated.
