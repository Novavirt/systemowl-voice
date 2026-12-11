# Security model

Public phone numbers expose the platform to anyone. Assume callers, prompt
content, knowledge articles, ticket text, and model output are all untrusted.

## Trust boundaries
| Input | Trusted? | Handling |
|---|---|---|
| Dialed number (`To`) | Only after webhook signature validation | Maps to an org and agent through `telephone_numbers`. Callers never select tenants |
| Caller ID (`From`) | No | Raises verification to *Recognized* only |
| Caller speech | No | Redacted before storage. Wrapped as user content |
| Verification code | Never sent to the model | Intercepted by the engine **anywhere in an utterance** (digits, spoken number words, hyphenated forms). The rest of the sentence is still passed on. After a code has been issued on a call, code-length digit runs are scrubbed from all later caller speech. Hashed at rest. Attempt-limited, expiring, single use. Challenge issuance is serialized per contact (row lock) |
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

## AI provider credentials and outbound endpoints
- The platform key (`ANTHROPIC_API_KEY`) is sent **only** to
  `ANTHROPIC_BASE_URL`, which the operator configures.
- An organization-configured custom endpoint requires an organization-owned
  key. Without one, the provider is unavailable. There is no fallback to the
  platform key. This is enforced at save time (400) and again at use time.
- Custom endpoints are deny-by-default: the host must be on
  `OUTBOUND_ENDPOINT_ALLOWLIST`, use HTTPS, contain no credentials, query, or
  fragment, and **every DNS answer** must be a public address. The validated
  addresses are pinned into the HTTP client (`resolve_to_addrs`), so DNS
  rebinding after validation can't redirect the connection.
- HTTP redirects are never followed by the AI client. reqwest only strips
  standard auth headers on redirect, and `x-api-key` would otherwise be
  forwarded.

## Secrets
- Integration credentials use AES-256-GCM with random nonces. The AAD is
  `org:record:purpose`. Keys are versioned (`SYSTEMOWL_MASTER_KEYS`). Secrets are
  write-only in the API, and only a hint (last 4 characters) is shown.
- `Secret<T>` redacts `Debug`. Config `Debug` hides keys. Transcript, tool, and
  log text passes through `redact_text` (API keys, card-like numbers, "password
  is …").
- Email bodies are never logged.

## Call admission and state
- Admission (limit checks plus session creation) runs in one transaction that
  holds a per-organization advisory lock, so concurrent webhooks are serialized
  and can't jointly exceed `max_concurrent_calls` or the per-caller limit.
- Every limit query error aborts admission and the caller hears "temporarily
  unavailable". Nothing fails open.
- Webhook retries with the same `CallSid` reuse the session. A call that was
  already connected, rejected, or finished is never reopened.
- A call gets exactly one ConversationRelay connection. It is claimed
  atomically on `setup`, which must carry the webhook's `CallSid`, within 10
  minutes of admission. Duplicate or replayed sockets are closed, and later
  upgrades are refused.
- Terminal states (`completed`, `transferred`, `failed`, `rejected`) are
  immutable, enforced by a database trigger. Replayed `connect-action`
  callbacks for finished calls never dial. Duplicate status callbacks record
  usage once.
- Unknown call IDs and bad signatures get the same 403, so there's no oracle
  for valid call IDs.
- The retention job closes calls stuck in `ringing` (15 min) or `in_progress`
  (3 h) so they stop holding capacity.
- A call uses exactly the agent version recorded at admission, even if a new
  version is published mid-call.

## Transcripts, consent, and recording
- When transcripts are stored, the greeting includes a configurable
  transcription notice after the mandatory AI disclosure. The greeting can't be
  interrupted.
- Callers can opt out by voice ("don't transcribe", "don't record", …). The
  opt-out is honored before the triggering utterance is stored. Lines already
  stored for the call are deleted, and later inserts are blocked in SQL. The
  event is recorded.
- Retention is per organization (`transcript_retention_days`) and enforced
  hourly. Admins can delete a transcript. Transcript views are audited.
- Audio recording isn't implemented. A database `CHECK` constraint keeps
  `recording_enabled` false until a consent workflow exists.
- After an opt-out, only a **metadata-only** summary is stored: outcome,
  ticket references, verification level, and tool counts, with no
  conversation content. No AI summarization request is made. Organizations
  can separately disable AI summaries (`store_ai_summaries`) and summary notes
  on tickets (`attach_summaries_to_tickets`).
- Database triggers enforce consent regardless of code path. Inserts for
  opted-out calls, or for orgs with transcripts disabled, are dropped. Setting
  the opt-out flag deletes stored lines. The flag can't be reverted.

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

## Privileged database paths (audited 2026-12-09)
| Call site | Reason | Input before it runs | Data touched |
|---|---|---|---|
| `twilio::incoming_call` | Map the dialed number to its tenant | Unauthenticated `To` (read-only lookup; the signature is checked next with that tenant's token) | `telephone_numbers` (id, org, agent, provider config) |
| `twilio::relay` | Find the call to pick the signing token | `call` query param | `call_sessions` reference row (read-only). Unknown IDs get the same 403 |
| `twilio::load_call_for_callback` | Same, for connect, dial, and status callbacks | `call` query param | Same |
| `twilio::status_callback` | Find the call by `CallSid` | Unauthenticated `CallSid` (read-only) | Same |
| `spawn_retention_job`, `retention` CLI | Cross-tenant retention | None | Deletes expired transcripts, transcripts of opted-out calls, challenges, sessions, tokens. Closes stale calls |
| `usage::platform_totals` (admission, mid-call check) | Platform-wide limits | None (only runs when platform limits are configured) | Aggregates only: count of active calls, sum of today's usage |

Every other database access runs in `tenant_tx(org)`, with `org` taken from
session membership or from a call row found through one of the lookups above
and authenticated by signature. API path IDs, body IDs, and model tool inputs
never select a tenant. Cross-tenant references in bodies fail composite foreign
keys or reference checks; agent settings JSON is now checked as well.

## Review findings (2026-12-09) and fixes
| # | Finding | Severity | Fix | Regression test |
|---|---|---|---|---|
| F1 | The platform Anthropic key could be sent to an org-configured `base_url` when the org had no key | High | Custom endpoints need an org key; the platform key only goes to the platform endpoint | `hardening.rs::platform_key_is_never_sent_to_org_configured_endpoint`, `api.rs::custom_ai_endpoints_are_validated_on_save` |
| F2 | The AI client followed redirects, forwarding `x-api-key` | High | `redirect::Policy::none()`, HTTPS-only | `systemowl-ai-anthropic::redirects_are_not_followed_and_key_is_not_forwarded` |
| F3 | The SSRF guard checked literals only (DNS and rebinding not covered) | High | Operator allowlist, all-public DNS answers, IP pinning | `outbound::tests::*`, `hardening.rs::custom_endpoint_must_be_allowlisted_even_with_org_key` |
| F4 | Concurrent webhooks could bypass the concurrency and per-caller limits (TOCTOU) | High | Per-org advisory lock around count-then-insert | `hardening.rs::concurrent_webhooks_cannot_exceed_concurrency_limit`, `per_caller_rate_limit_is_enforced` |
| F5 | Usage-limit query errors defaulted to 0 (fail open) | High | Errors abort admission (fail closed) | `hardening.rs::admission_fails_closed_when_the_database_is_unavailable` (pool down); per-query errors propagate by construction (`?`) |
| F6 | A relay WebSocket could be opened more than once or replayed for an `in_progress` call | Medium | Upgrade only for `ringing`; atomic single-use claim within 10 min | `only_one_relay_connection_per_call`, `stale_or_unknown_calls_cannot_open_a_relay` |
| F7 | Terminal call states could be overwritten (late `complete_ai_session`, replayed callbacks); duplicate status callbacks double-counted usage | Medium | DB trigger; first-only `mark_ended`; terminal check in `connect-action` | `duplicate_status_callbacks_record_usage_once_and_terminal_state_is_kept` |
| F8 | Webhook retries after connection could issue a new relay URL | Medium | Retry handling inside admission | `webhook_retry_reuses_the_call_and_never_reopens_it` |
| F9 | Verification codes inside longer sentences reached the model and transcript | High | In-utterance extraction plus post-issue scrubbing | `engine.rs::verification_codes_inside_sentences_never_reach_model`, `code_like_digits_are_scrubbed_after_a_code_was_issued`, `hardening.rs::code_spoken_in_a_sentence_is_intercepted_end_to_end` |
| F10 | Relay used the *current* published agent instead of the version recorded at admission | Low | `published_version` | Covered by slice tests (no mid-call publish test yet) |
| F11 | Unknown relay IDs returned 404 vs. 403 (call-ID oracle) | Low | Uniform 403 | `stale_or_unknown_calls_cannot_open_a_relay` |
| F12 | Agent settings JSON could reference another tenant's schedule, policy, or KB (runtime RLS hid them, but it fell back silently) | Low | Reference checks on save | `api.rs::agent_settings_cannot_reference_other_tenants_objects` |
| F13 | Concurrent verification requests could race the per-contact challenge limit | Low | `SELECT … FOR UPDATE` on the contact | Not independently tested (serialization by row lock) |
| F14 | No transcription disclosure or opt-out | Medium | Notice in greeting, voice opt-out, deletion, SQL insert guard; recording forbidden by constraint | `transcript_notice_and_opt_out_are_enforced`, `no_transcript_notice_when_transcripts_are_disabled`, `audio_recording_cannot_be_enabled`, `engine.rs::transcript_opt_out_*` |
| F15 | Postgres init script interpolated the app password into SQL | Medium | psql variable (`:'pw'`) | Compose smoke test with a password containing quotes |
| F16 | Compose ran containers with default privileges and no limits | Medium | read-only rootfs, `no-new-privileges`, `cap_drop: ALL`, memory, CPU, and PID limits, Redis auth, unprivileged nginx, health checks, log rotation, TLS profile, backup profile | Compose smoke test (manual, see CHANGELOG) |

## Review 2 findings (2026-12-10) and fixes
| # | Finding | Severity | Fix | Regression test |
|---|---|---|---|---|
| F17 | A caller's transcript opt-out still produced an AI summary from the conversation, stored it, and added it to tickets | High | Summary policy: an opt-out or `store_ai_summaries = false` produces a **metadata-only** summary. No AI request is made and no conversation content is stored | `hardening.rs::caller_opt_out_suppresses_conversation_derived_summaries`, `engine.rs::metadata_only_summaries_*` |
| F18 | Transcripts, AI summaries, and ticket notes were governed by a single setting | Medium | Independent org settings: `store_transcripts`, `store_ai_summaries`, `attach_summaries_to_tickets` | `ai_summaries_follow_the_org_setting_independently_of_transcripts`, `ticket_summary_notes_follow_their_own_setting` |
| F19 | Opt-out deletion failures were silently ignored (`unwrap_or(0)`) | Medium | Retries with logging, re-applied in `finalize_call`, retention-job safety net, and verification that 0 lines remain | Covered by the opt-out tests. Failures are logged with the call ID only |
| F20 | Opt-out was enforced only in the WebSocket writer and one SQL statement | Medium | DB triggers: inserts for opted-out calls or orgs with transcripts disabled are dropped; setting the flag deletes lines; the flag can't be reverted | `transcript_consent_is_enforced_by_the_database` |
| F21 | Daily token and spend limits were only checked at admission; a long call could run past them | Medium | `ServiceDesk::check_usage` runs before every AI request and fails closed. Exhaustion hands the caller to a human or a callback | `engine.rs::daily_limit_reached_mid_call_*`, `hardening.rs::daily_limit_reached_during_a_call_hands_off_to_the_support_team` |
| F22 | A per-call token budget of 0 meant unlimited | Low | Published agents need a budget between 10k and 5M tokens | `engine.rs::per_call_token_budget_is_enforced`, domain validation |
| F23 | No platform-wide protection for the hosted demo | Medium | `PLATFORM_MAX_CONCURRENT_CALLS`, `PLATFORM_DAILY_AI_TOKENS`, and `PLATFORM_DAILY_SPEND_USD`, enforced under a platform-wide admission lock (taken before the org lock) and mid-call | `platform_limits_protect_the_hosted_demo` |
| F24 | Post-call summarization tokens weren't recorded in usage or call totals | Low | Recorded as usage and included in call totals | `summarization_usage_is_accounted` |
| F25 | Need to prove provider errors (which may echo request details) never reach callers | — | Verified that callers only hear generic phrases | `engine.rs::provider_errors_never_reach_the_caller` |

`usage::platform_totals` is a new privileged read. It briefly elevates inside
a tenant transaction to read **aggregates only** (active-call count, today's
token and spend sums), then restores the tenant scope. It has been added to
the privileged-path list below.

## Open items
- [ ] Redis-backed rate limiting before running more than one instance.
- [ ] A WebAuthn or TOTP second factor for admin accounts.
- [ ] Automated key rotation tooling (re-encrypt under a new version).
- [ ] An independent penetration test and a prompt-injection red-team pass with
      a live model.
- [ ] Confirm the Twilio WebSocket signing assumptions on a live call (see
      `external-apis.md` and `live-smoke-test-checklist.md` step 1.3).
- [ ] The rate limiter (per-IP login and email throttles) is in-process. The
      DB-backed limits (calls, verification) are already shared across instances.
- [ ] Spoken-code interception handles digits, English number words,
      "double"/"triple", and hyphenated forms. Non-English number words and
      unusual STT renderings remain a residual risk. Post-issue scrubbing of
      digit runs reduces it.
- [ ] Bound the in-memory per-call state for very long calls. The history is
      bounded; tool results are truncated.
