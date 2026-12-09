-- Production hardening (v0.1.0):
--  * transcript disclosure / opt-out
--  * audio recording cannot be enabled (no consent workflow exists yet)
--  * terminal call states are immutable
--  * one ConversationRelay connection per call (replay protection)

ALTER TABLE organizations
    ADD COLUMN transcript_notice text NOT NULL
        DEFAULT 'This call is transcribed to help our support team. If you''d prefer it isn''t, just say "don''t transcribe".',
    ADD CONSTRAINT organizations_recording_not_supported CHECK (NOT recording_enabled);

ALTER TABLE call_sessions
    ADD COLUMN transcript_opt_out boolean NOT NULL DEFAULT false,
    ADD COLUMN relay_claimed_at timestamptz,
    ADD CONSTRAINT call_sessions_recording_not_supported CHECK (NOT recording_enabled);

-- Once a call reaches a terminal state its status never changes again
-- (late/duplicate/replayed callbacks cannot resurrect or rewrite it).
CREATE FUNCTION call_sessions_keep_terminal_status() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status IN ('completed', 'transferred', 'failed', 'rejected') AND NEW.status IS DISTINCT FROM OLD.status THEN
        NEW.status := OLD.status;
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER call_sessions_terminal_guard
    BEFORE UPDATE OF status ON call_sessions
    FOR EACH ROW EXECUTE FUNCTION call_sessions_keep_terminal_status();

CREATE INDEX call_sessions_active ON call_sessions (organization_id, status) WHERE status IN ('ringing', 'in_progress');
