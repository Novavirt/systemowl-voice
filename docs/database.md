# Database and tenancy

PostgreSQL 17 with pgvector. UUIDv7 keys, `timestamptz` everywhere. Migrations
live in `migrations/` and are embedded in the binary, then applied on startup
(`RUN_MIGRATIONS=true`) or with `systemowl-voice migrate`.

## Hierarchy
`platform → organizations → customers → customer_sites → contacts / managed_devices`

An internal IT organization gets a default "<Org> Employees" customer at
creation (`is_internal_default`), so it never has to model MSP-style customers.

## Table groups
| Group | Tables |
|---|---|
| Identity (global, app-enforced) | `users`, `sessions`, `email_tokens`, `organizations`, `organization_memberships`, `invitations`, `roles`, `permissions`, `role_permissions`, `platform_access_grants`, `provider_pricing` |
| Directory | `customers`, `customer_sites`, `contacts`, `contact_verifications`, `managed_devices`, `device_alerts` |
| Voice | `voice_agents`, `voice_agent_versions`, `telephone_numbers`, `provider_configurations`, `integration_credentials`, `integration_mappings` |
| Policy | `business_hour_schedules`, `business_hour_windows`, `holidays`, `schedule_closures`, `escalation_policies`, `escalation_destinations` |
| Knowledge | `knowledge_bases`, `knowledge_articles` (with a generated `tsvector`), `knowledge_article_versions`, `knowledge_chunks` (`vector(1536)`, HNSW) |
| Calls | `call_sessions`, `call_events`, `call_transcripts`, `call_summaries`, `tool_executions` |
| Service | `ticket_sequences`, `support_tickets`, `ticket_notes`, `callback_requests` |
| Reporting | `usage_records`, `audit_logs` |

## Row-level security
Every tenant table has this policy:

```sql
USING (app_privileged() OR organization_id = app_current_org())
WITH CHECK (app_privileged() OR organization_id = app_current_org())
```

`ENABLE` and `FORCE ROW LEVEL SECURITY` are both set. `Db::tenant_tx(org)` sets
`app.org_id` with `set_config(…, true)`, which is transaction-local and safe
with pooling. Queries made without the setting see nothing.

Cross-tenant references are impossible by construction: child tables reference
`(organization_id, id)` composite keys.

## Idempotency
- `support_tickets (organization_id, idempotency_key)` and
  `ticket_notes (organization_id, idempotency_key)` are unique, as is
  `callback_requests (organization_id, idempotency_key)`.
- `call_sessions (provider, provider_call_id)` is unique, so a Twilio webhook
  retry reuses the same session.

## Retention
The hourly job (`systemowl-voice retention` for a one-off run) deletes
transcripts past `transcript_expires_at`, which is set from the org's
`transcript_retention_days` when the call ends. It also deletes old verification
challenges, expired or revoked sessions, and used email tokens.

## Backup and restore
```bash
# Backup (compose)
docker compose exec -T postgres pg_dump -U postgres -Fc systemowl > systemowl-$(date +%F).dump
# Restore into an empty database owned by systemowl_app
docker compose exec -T postgres pg_restore -U postgres -d systemowl --no-owner --role=systemowl_app < systemowl-2027-01-20.dump
```
Back up `SYSTEMOWL_MASTER_KEYS` separately and securely. Without them, stored
integration credentials can't be decrypted. Everything else stays readable.
