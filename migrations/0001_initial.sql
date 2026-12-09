-- SystemOwl Voice initial schema.
--
-- Tenant isolation: every tenant-owned table has `organization_id`, a
-- composite unique key (organization_id, id) used by composite foreign keys so
-- rows can never reference another tenant's rows, and FORCED row-level
-- security keyed on the transaction-local setting `app.org_id`.
-- Reviewed privileged code paths set `app.privileged = 'on'` (see
-- crates/database/src/lib.rs, `Db::system_tx`).
--
-- The application must connect as a role WITHOUT SUPERUSER or BYPASSRLS.

CREATE EXTENSION IF NOT EXISTS vector;

CREATE FUNCTION app_current_org() RETURNS uuid LANGUAGE sql STABLE AS
$$ SELECT nullif(current_setting('app.org_id', true), '')::uuid $$;

CREATE FUNCTION app_privileged() RETURNS boolean LANGUAGE sql STABLE AS
$$ SELECT coalesce(current_setting('app.privileged', true), '') = 'on' $$;

-- ---------------------------------------------------------------------------
-- Platform, identity, and access (application-enforced; no tenant RLS)
-- ---------------------------------------------------------------------------

CREATE TABLE organizations (
    id uuid PRIMARY KEY,
    name text NOT NULL,
    slug text NOT NULL UNIQUE,
    kind text NOT NULL CHECK (kind IN ('msp', 'internal_it')),
    ticketing_mode text NOT NULL DEFAULT 'local' CHECK (ticketing_mode IN ('local', 'external')),
    rmm_mode text NOT NULL DEFAULT 'none' CHECK (rmm_mode IN ('none', 'demo', 'external')),
    transcript_retention_days integer NOT NULL DEFAULT 90 CHECK (transcript_retention_days BETWEEN 0 AND 3650),
    store_transcripts boolean NOT NULL DEFAULT true,
    recording_enabled boolean NOT NULL DEFAULT false,
    limits jsonb NOT NULL DEFAULT '{}'::jsonb,
    branding jsonb NOT NULL DEFAULT '{}'::jsonb,
    default_schedule_id uuid,
    default_escalation_policy_id uuid,
    is_demo boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE users (
    id uuid PRIMARY KEY,
    email text NOT NULL,
    display_name text NOT NULL,
    password_hash text NOT NULL,
    email_verified_at timestamptz,
    is_platform_admin boolean NOT NULL DEFAULT false,
    failed_login_count integer NOT NULL DEFAULT 0,
    locked_until timestamptz,
    disabled_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_email_lower ON users (lower(email));

CREATE TABLE roles (
    key text PRIMARY KEY,
    name text NOT NULL,
    description text NOT NULL
);

CREATE TABLE permissions (
    key text PRIMARY KEY,
    description text NOT NULL
);

CREATE TABLE role_permissions (
    role_key text NOT NULL REFERENCES roles (key),
    permission_key text NOT NULL REFERENCES permissions (key),
    PRIMARY KEY (role_key, permission_key)
);

CREATE TABLE organization_memberships (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role text NOT NULL REFERENCES roles (key),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, user_id)
);
CREATE INDEX organization_memberships_user ON organization_memberships (user_id);

CREATE TABLE invitations (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    email text NOT NULL,
    role text NOT NULL REFERENCES roles (key),
    token_hash text NOT NULL UNIQUE,
    invited_by uuid REFERENCES users (id) ON DELETE SET NULL,
    expires_at timestamptz NOT NULL,
    accepted_at timestamptz,
    revoked_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE sessions (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    token_hash text NOT NULL UNIQUE,
    csrf_token text NOT NULL,
    ip text,
    user_agent text,
    created_at timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz
);
CREATE INDEX sessions_user ON sessions (user_id);

CREATE TABLE email_tokens (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    purpose text NOT NULL CHECK (purpose IN ('verify_email', 'password_reset')),
    token_hash text NOT NULL UNIQUE,
    expires_at timestamptz NOT NULL,
    used_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- Explicit, time-bounded, audited grants letting a platform administrator view
-- a tenant's data (break-glass). Platform admins have no tenant access otherwise.
CREATE TABLE platform_access_grants (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    reason text NOT NULL,
    approved_by uuid REFERENCES users (id),
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- Platform-level pricing used for *estimated* costs (never invoices).
CREATE TABLE provider_pricing (
    id uuid PRIMARY KEY,
    provider text NOT NULL,
    metric text NOT NULL,
    model text NOT NULL DEFAULT '',
    unit text NOT NULL,
    unit_price_usd numeric(18, 9) NOT NULL,
    effective_from timestamptz NOT NULL DEFAULT now(),
    notes text NOT NULL DEFAULT '',
    UNIQUE (provider, metric, model, effective_from)
);

-- ---------------------------------------------------------------------------
-- Tenant directory
-- ---------------------------------------------------------------------------

CREATE TABLE business_hour_schedules (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name text NOT NULL,
    timezone text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, name)
);

CREATE TABLE business_hour_windows (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    schedule_id uuid NOT NULL,
    day smallint NOT NULL CHECK (day BETWEEN 1 AND 7), -- ISO: 1 = Monday
    start_minute smallint NOT NULL CHECK (start_minute BETWEEN 0 AND 1439),
    end_minute smallint NOT NULL CHECK (end_minute BETWEEN 1 AND 1440),
    CHECK (end_minute > start_minute),
    FOREIGN KEY (organization_id, schedule_id) REFERENCES business_hour_schedules (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE holidays (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    schedule_id uuid NOT NULL,
    date date NOT NULL,
    name text NOT NULL,
    UNIQUE (schedule_id, date),
    FOREIGN KEY (organization_id, schedule_id) REFERENCES business_hour_schedules (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE schedule_closures (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    schedule_id uuid NOT NULL,
    starts_at timestamptz NOT NULL,
    ends_at timestamptz NOT NULL,
    reason text NOT NULL,
    CHECK (ends_at > starts_at),
    FOREIGN KEY (organization_id, schedule_id) REFERENCES business_hour_schedules (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE escalation_policies (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name text NOT NULL,
    policy jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, name)
);

CREATE TABLE escalation_destinations (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    label text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('phone', 'sip', 'queue')),
    target text NOT NULL,
    available boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id)
);

CREATE TABLE customers (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name text NOT NULL,
    plan text,
    is_internal_default boolean NOT NULL DEFAULT false,
    schedule_id uuid,
    escalation_policy_id uuid,
    notes text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, name),
    FOREIGN KEY (organization_id, schedule_id) REFERENCES business_hour_schedules (organization_id, id),
    FOREIGN KEY (organization_id, escalation_policy_id) REFERENCES escalation_policies (organization_id, id)
);

CREATE TABLE customer_sites (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    customer_id uuid NOT NULL,
    name text NOT NULL,
    address text NOT NULL DEFAULT '',
    timezone text,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE contacts (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    customer_id uuid NOT NULL,
    site_id uuid,
    first_name text NOT NULL,
    last_name text NOT NULL,
    email text,
    phone_e164 text,
    mobile_e164 text,
    title text,
    is_vip boolean NOT NULL DEFAULT false,
    active boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, site_id) REFERENCES customer_sites (organization_id, id)
);
CREATE INDEX contacts_phone ON contacts (organization_id, phone_e164);
CREATE INDEX contacts_mobile ON contacts (organization_id, mobile_e164);

CREATE TABLE managed_devices (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    customer_id uuid NOT NULL,
    site_id uuid,
    assigned_contact_id uuid,
    hostname text NOT NULL,
    device_type text NOT NULL DEFAULT 'workstation',
    os text,
    online boolean NOT NULL DEFAULT false,
    last_seen_at timestamptz,
    health jsonb NOT NULL DEFAULT '{}'::jsonb,
    is_synthetic boolean NOT NULL DEFAULT false,
    external_ref text,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, customer_id, hostname),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, site_id) REFERENCES customer_sites (organization_id, id),
    FOREIGN KEY (organization_id, assigned_contact_id) REFERENCES contacts (organization_id, id)
);

CREATE TABLE device_alerts (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    customer_id uuid NOT NULL,
    device_id uuid,
    severity text NOT NULL CHECK (severity IN ('info', 'warning', 'critical')),
    title text NOT NULL,
    raised_at timestamptz NOT NULL DEFAULT now(),
    resolved_at timestamptz,
    is_synthetic boolean NOT NULL DEFAULT false,
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, device_id) REFERENCES managed_devices (organization_id, id) ON DELETE CASCADE
);

-- ---------------------------------------------------------------------------
-- Providers, credentials, integrations
-- ---------------------------------------------------------------------------

CREATE TABLE integration_credentials (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    provider text NOT NULL,
    purpose text NOT NULL,
    -- AES-256-GCM; AAD binds ciphertext to (organization_id, id, purpose).
    ciphertext bytea NOT NULL,
    nonce bytea NOT NULL,
    key_version integer NOT NULL DEFAULT 1,
    hint text NOT NULL DEFAULT '', -- e.g. last 4 characters, safe to display
    created_at timestamptz NOT NULL DEFAULT now(),
    rotated_at timestamptz,
    UNIQUE (organization_id, id)
);

CREATE TABLE provider_configurations (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('telephony', 'ai', 'embedding', 'psa', 'rmm', 'email')),
    provider text NOT NULL,
    display_name text NOT NULL,
    settings jsonb NOT NULL DEFAULT '{}'::jsonb, -- non-secret settings only
    credential_id uuid,
    is_default boolean NOT NULL DEFAULT false,
    enabled boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, credential_id) REFERENCES integration_credentials (organization_id, id)
);
CREATE UNIQUE INDEX provider_configurations_default ON provider_configurations (organization_id, kind) WHERE is_default;

CREATE TABLE integration_mappings (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    integration text NOT NULL,
    entity_type text NOT NULL CHECK (entity_type IN ('customer', 'site', 'contact', 'device', 'ticket')),
    local_id uuid NOT NULL,
    external_id text NOT NULL,
    synced_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, integration, entity_type, local_id),
    UNIQUE (organization_id, integration, entity_type, external_id)
);

-- ---------------------------------------------------------------------------
-- Voice agents and numbers
-- ---------------------------------------------------------------------------

CREATE TABLE voice_agents (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    enabled boolean NOT NULL DEFAULT true,
    draft_config jsonb NOT NULL,
    published_version_id uuid,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, name)
);

CREATE TABLE voice_agent_versions (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    agent_id uuid NOT NULL,
    version integer NOT NULL,
    config jsonb NOT NULL,
    published_by uuid REFERENCES users (id) ON DELETE SET NULL,
    published_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (agent_id, version),
    FOREIGN KEY (organization_id, agent_id) REFERENCES voice_agents (organization_id, id) ON DELETE CASCADE
);

ALTER TABLE voice_agents
    ADD FOREIGN KEY (organization_id, published_version_id) REFERENCES voice_agent_versions (organization_id, id)
    DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE telephone_numbers (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    e164 text NOT NULL,
    provider text NOT NULL DEFAULT 'twilio',
    provider_config_id uuid,
    agent_id uuid,
    label text NOT NULL DEFAULT '',
    active boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, provider_config_id) REFERENCES provider_configurations (organization_id, id),
    FOREIGN KEY (organization_id, agent_id) REFERENCES voice_agents (organization_id, id) ON DELETE SET NULL (agent_id)
);
-- A public number maps to exactly one tenant platform-wide.
CREATE UNIQUE INDEX telephone_numbers_e164 ON telephone_numbers (provider, e164);

-- ---------------------------------------------------------------------------
-- Knowledge
-- ---------------------------------------------------------------------------

CREATE TABLE knowledge_bases (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    customer_id uuid,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE knowledge_articles (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    knowledge_base_id uuid NOT NULL,
    customer_id uuid, -- denormalized from knowledge base for filtering
    category text NOT NULL DEFAULT 'general',
    status text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published', 'archived')),
    title text NOT NULL,
    latest_version integer NOT NULL DEFAULT 1,
    published_version integer,
    published_title text,
    published_body text,
    search_tsv tsvector GENERATED ALWAYS AS (
        setweight(to_tsvector('english', coalesce(published_title, '')), 'A') ||
        setweight(to_tsvector('english', coalesce(category, '')), 'B') ||
        setweight(to_tsvector('english', coalesce(published_body, '')), 'C')
    ) STORED,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, knowledge_base_id) REFERENCES knowledge_bases (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE CASCADE
);
CREATE INDEX knowledge_articles_tsv ON knowledge_articles USING gin (search_tsv);

CREATE TABLE knowledge_article_versions (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    article_id uuid NOT NULL,
    version integer NOT NULL,
    title text NOT NULL,
    body text NOT NULL,
    format text NOT NULL DEFAULT 'markdown' CHECK (format IN ('markdown', 'text')),
    created_by uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (article_id, version),
    FOREIGN KEY (organization_id, article_id) REFERENCES knowledge_articles (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE knowledge_chunks (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    article_id uuid NOT NULL,
    version integer NOT NULL,
    chunk_index integer NOT NULL,
    content text NOT NULL,
    embedding vector(1536),
    embedding_model text,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (article_id, version, chunk_index),
    FOREIGN KEY (organization_id, article_id) REFERENCES knowledge_articles (organization_id, id) ON DELETE CASCADE
);
CREATE INDEX knowledge_chunks_embedding ON knowledge_chunks USING hnsw (embedding vector_cosine_ops);

-- ---------------------------------------------------------------------------
-- Calls
-- ---------------------------------------------------------------------------

CREATE TABLE call_sessions (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    customer_id uuid,
    contact_id uuid,
    agent_id uuid,
    agent_version_id uuid,
    telephone_number_id uuid,
    provider text NOT NULL,
    provider_call_id text NOT NULL,
    provider_session_id text,
    from_number text NOT NULL,
    to_number text NOT NULL,
    direction text NOT NULL DEFAULT 'inbound',
    status text NOT NULL DEFAULT 'ringing'
        CHECK (status IN ('ringing', 'in_progress', 'completed', 'transferred', 'failed', 'rejected')),
    verification_level text NOT NULL DEFAULT 'anonymous',
    outcome text,
    end_reason jsonb,
    escalation jsonb,
    started_at timestamptz NOT NULL DEFAULT now(),
    connected_at timestamptz,
    ended_at timestamptz,
    duration_seconds integer,
    ai_input_tokens bigint NOT NULL DEFAULT 0,
    ai_output_tokens bigint NOT NULL DEFAULT 0,
    tool_calls integer NOT NULL DEFAULT 0,
    interruptions integer NOT NULL DEFAULT 0,
    recording_enabled boolean NOT NULL DEFAULT false,
    transcript_expires_at timestamptz,
    UNIQUE (organization_id, id),
    UNIQUE (provider, provider_call_id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE SET NULL (customer_id),
    FOREIGN KEY (organization_id, contact_id) REFERENCES contacts (organization_id, id) ON DELETE SET NULL (contact_id),
    FOREIGN KEY (organization_id, agent_id) REFERENCES voice_agents (organization_id, id) ON DELETE SET NULL (agent_id),
    FOREIGN KEY (organization_id, agent_version_id) REFERENCES voice_agent_versions (organization_id, id),
    FOREIGN KEY (organization_id, telephone_number_id) REFERENCES telephone_numbers (organization_id, id) ON DELETE SET NULL (telephone_number_id)
);
CREATE INDEX call_sessions_started ON call_sessions (organization_id, started_at DESC);

CREATE TABLE call_events (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    call_session_id uuid NOT NULL,
    kind text NOT NULL,
    data jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, call_session_id) REFERENCES call_sessions (organization_id, id) ON DELETE CASCADE
);
CREATE INDEX call_events_call ON call_events (call_session_id, created_at);

CREATE TABLE call_transcripts (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    call_session_id uuid NOT NULL,
    seq integer NOT NULL,
    speaker text NOT NULL CHECK (speaker IN ('caller', 'agent', 'system')),
    text text NOT NULL,
    interrupted boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (call_session_id, seq),
    FOREIGN KEY (organization_id, call_session_id) REFERENCES call_sessions (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE call_summaries (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    call_session_id uuid NOT NULL UNIQUE,
    summary jsonb NOT NULL,
    generated_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, call_session_id) REFERENCES call_sessions (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE tool_executions (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    call_session_id uuid NOT NULL,
    tool text NOT NULL,
    status text NOT NULL,
    duration_ms integer NOT NULL,
    input jsonb NOT NULL DEFAULT '{}'::jsonb,
    output_summary text NOT NULL DEFAULT '',
    idempotency_key text,
    verification_level text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, call_session_id) REFERENCES call_sessions (organization_id, id) ON DELETE CASCADE
);
CREATE INDEX tool_executions_call ON tool_executions (call_session_id, created_at);

-- Verification challenges. Codes are stored only as salted hashes.
CREATE TABLE contact_verifications (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    contact_id uuid NOT NULL,
    call_session_id uuid,
    channel text NOT NULL CHECK (channel IN ('email')),
    code_hash text NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    max_attempts integer NOT NULL,
    expires_at timestamptz NOT NULL,
    consumed_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, contact_id) REFERENCES contacts (organization_id, id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, call_session_id) REFERENCES call_sessions (organization_id, id) ON DELETE CASCADE
);
CREATE INDEX contact_verifications_contact ON contact_verifications (contact_id, created_at DESC);

-- ---------------------------------------------------------------------------
-- Ticketing (local provider) and callbacks
-- ---------------------------------------------------------------------------

CREATE TABLE ticket_sequences (
    organization_id uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    next_number bigint NOT NULL DEFAULT 1001
);

CREATE TABLE support_tickets (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    customer_id uuid,
    contact_id uuid,
    number bigint NOT NULL,
    reference text NOT NULL,
    subject text NOT NULL,
    description text NOT NULL,
    status text NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'open', 'in_progress', 'waiting_on_customer', 'resolved', 'closed')),
    priority text NOT NULL CHECK (priority IN ('low', 'medium', 'high', 'critical')),
    category text,
    source text NOT NULL DEFAULT 'voice',
    source_call_id uuid,
    restricted_intake boolean NOT NULL DEFAULT false,
    idempotency_key text,
    assigned_user_id uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, idempotency_key),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE SET NULL (customer_id),
    FOREIGN KEY (organization_id, contact_id) REFERENCES contacts (organization_id, id) ON DELETE SET NULL (contact_id),
    FOREIGN KEY (organization_id, source_call_id) REFERENCES call_sessions (organization_id, id) ON DELETE SET NULL (source_call_id)
);
CREATE INDEX support_tickets_contact ON support_tickets (organization_id, contact_id, updated_at DESC);

CREATE TABLE ticket_notes (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL,
    ticket_id uuid NOT NULL,
    author_kind text NOT NULL CHECK (author_kind IN ('caller', 'technician', 'system', 'ai_agent')),
    author_user_id uuid REFERENCES users (id) ON DELETE SET NULL,
    body text NOT NULL,
    is_public boolean NOT NULL DEFAULT true,
    idempotency_key text,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, idempotency_key),
    FOREIGN KEY (organization_id, ticket_id) REFERENCES support_tickets (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE callback_requests (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    call_session_id uuid,
    customer_id uuid,
    contact_id uuid,
    phone text NOT NULL,
    reason text NOT NULL,
    priority text NOT NULL DEFAULT 'normal' CHECK (priority IN ('normal', 'high')),
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'completed', 'cancelled')),
    idempotency_key text,
    created_at timestamptz NOT NULL DEFAULT now(),
    completed_at timestamptz,
    UNIQUE (organization_id, idempotency_key),
    FOREIGN KEY (organization_id, call_session_id) REFERENCES call_sessions (organization_id, id) ON DELETE SET NULL (call_session_id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id) ON DELETE SET NULL (customer_id),
    FOREIGN KEY (organization_id, contact_id) REFERENCES contacts (organization_id, id) ON DELETE SET NULL (contact_id)
);

-- ---------------------------------------------------------------------------
-- Usage and audit
-- ---------------------------------------------------------------------------

CREATE TABLE usage_records (
    id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    call_session_id uuid,
    metric text NOT NULL CHECK (metric IN ('call_seconds', 'ai_input_tokens', 'ai_output_tokens', 'ai_cache_read_tokens', 'embedding_tokens', 'tool_executions', 'verification_emails')),
    quantity numeric(20, 4) NOT NULL,
    provider text NOT NULL,
    model text NOT NULL DEFAULT '',
    estimated_cost_usd numeric(18, 9),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, call_session_id) REFERENCES call_sessions (organization_id, id) ON DELETE SET NULL (call_session_id)
);
CREATE INDEX usage_records_org_time ON usage_records (organization_id, recorded_at);

CREATE TABLE audit_logs (
    id uuid PRIMARY KEY,
    organization_id uuid REFERENCES organizations (id) ON DELETE CASCADE, -- NULL for platform events
    actor_kind text NOT NULL CHECK (actor_kind IN ('user', 'platform_admin', 'system', 'ai_agent', 'caller')),
    actor_user_id uuid REFERENCES users (id) ON DELETE SET NULL,
    action text NOT NULL,
    target_type text,
    target_id text,
    metadata jsonb NOT NULL DEFAULT '{}'::jsonb,
    ip text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX audit_logs_org_time ON audit_logs (organization_id, created_at DESC);

-- ---------------------------------------------------------------------------
-- Deferred cross-references
-- ---------------------------------------------------------------------------

ALTER TABLE organizations
    ADD FOREIGN KEY (id, default_schedule_id) REFERENCES business_hour_schedules (organization_id, id) DEFERRABLE INITIALLY DEFERRED,
    ADD FOREIGN KEY (id, default_escalation_policy_id) REFERENCES escalation_policies (organization_id, id) DEFERRABLE INITIALLY DEFERRED;

-- ---------------------------------------------------------------------------
-- Row-level security
-- ---------------------------------------------------------------------------

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'business_hour_schedules', 'business_hour_windows', 'holidays', 'schedule_closures',
        'escalation_policies', 'escalation_destinations', 'customers', 'customer_sites', 'contacts',
        'managed_devices', 'device_alerts', 'integration_credentials', 'provider_configurations',
        'integration_mappings', 'voice_agents', 'voice_agent_versions', 'telephone_numbers',
        'knowledge_bases', 'knowledge_articles', 'knowledge_article_versions', 'knowledge_chunks',
        'call_sessions', 'call_events', 'call_transcripts', 'call_summaries', 'tool_executions',
        'contact_verifications', 'ticket_sequences', 'support_tickets', 'ticket_notes',
        'callback_requests', 'usage_records', 'audit_logs'
    ] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format(
            'CREATE POLICY tenant_isolation ON %I USING (app_privileged() OR organization_id = app_current_org()) '
            'WITH CHECK (app_privileged() OR organization_id = app_current_org())', t);
    END LOOP;
END $$;

-- ---------------------------------------------------------------------------
-- Reference data
-- ---------------------------------------------------------------------------

INSERT INTO roles (key, name, description) VALUES
    ('platform_administrator', 'Platform Administrator', 'Operates the platform. No tenant data access without an audited grant.'),
    ('organization_owner', 'Organization Owner', 'Full control of an organization, including billing-adjacent settings and deletion.'),
    ('organization_administrator', 'Organization Administrator', 'Manages members, agents, numbers, integrations, and policies.'),
    ('service_desk_manager', 'Service Desk Manager', 'Manages agents, knowledge, policies, and reviews calls.'),
    ('technician', 'Technician', 'Works tickets and reviews calls and transcripts.'),
    ('read_only_auditor', 'Read-Only Auditor', 'Read-only access to configuration, calls metadata, usage, and audit logs.');

INSERT INTO permissions (key, description) VALUES
    ('platform_manage', 'Manage platform-level settings'),
    ('org_manage', 'Manage organization settings'),
    ('members_manage', 'Invite and manage members'),
    ('agents_read', 'View voice agents'),
    ('agents_write', 'Edit voice agent drafts'),
    ('agents_publish', 'Publish voice agent versions'),
    ('numbers_manage', 'Manage telephone numbers'),
    ('calls_read', 'View call records'),
    ('transcripts_read', 'View call transcripts'),
    ('transcripts_delete', 'Delete call transcripts'),
    ('tickets_read', 'View tickets'),
    ('tickets_write', 'Create and update tickets'),
    ('directory_read', 'View customers, contacts, devices'),
    ('directory_write', 'Manage customers, contacts, devices'),
    ('knowledge_read', 'View knowledge base'),
    ('knowledge_write', 'Manage knowledge base'),
    ('integrations_manage', 'Manage integrations and credentials'),
    ('policies_manage', 'Manage business hours and escalation policies'),
    ('usage_read', 'View usage and estimated costs'),
    ('audit_read', 'View audit logs');

-- Estimated pricing (USD). Update via the platform API; these are estimates, not invoices.
INSERT INTO provider_pricing (id, provider, metric, model, unit, unit_price_usd, notes) VALUES
    ('01930000-0000-7000-8000-000000000001', 'anthropic', 'ai_input_tokens', 'claude-opus-5-5', 'token', 0.000004, 'List price $4/MTok'),
    ('01930000-0000-7000-8000-000000000002', 'anthropic', 'ai_output_tokens', 'claude-opus-5-5', 'token', 0.00002, 'List price $20/MTok'),
    ('01930000-0000-7000-8000-000000000003', 'anthropic', 'ai_input_tokens', 'claude-sonnet-5-5', 'token', 0.000002, 'List price $2/MTok'),
    ('01930000-0000-7000-8000-000000000004', 'anthropic', 'ai_output_tokens', 'claude-sonnet-5-5', 'token', 0.00001, 'List price $10/MTok'),
    ('01930000-0000-7000-8000-000000000005', 'anthropic', 'ai_input_tokens', 'claude-haiku-5-5', 'token', 0.0000001, 'List price $0.10/MTok'),
    ('01930000-0000-7000-8000-000000000006', 'anthropic', 'ai_output_tokens', 'claude-haiku-5-5', 'token', 0.0000005, 'List price $0.50/MTok'),
    ('01930000-0000-7000-8000-000000000007', 'twilio', 'call_seconds', 'conversationrelay', 'second', 0.0, 'Set from your Twilio pricing; voice + ConversationRelay per-minute rates vary');
