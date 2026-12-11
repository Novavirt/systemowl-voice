-- Privacy settings are distinct:
--   store_transcripts            verbatim transcript lines
--   store_ai_summaries           conversation-derived (AI) summaries
--   attach_summaries_to_tickets  summary notes added to tickets created on the call
-- A caller's transcript opt-out also suppresses conversation-derived summaries
-- for that call (metadata-only summary instead).

ALTER TABLE organizations
    ADD COLUMN store_ai_summaries boolean NOT NULL DEFAULT true,
    ADD COLUMN attach_summaries_to_tickets boolean NOT NULL DEFAULT true;

ALTER TABLE call_summaries
    ADD COLUMN content_derived boolean NOT NULL DEFAULT true;

-- Persistence-layer enforcement: transcript lines are never stored for a call
-- whose caller opted out, or for an organization that disabled transcripts,
-- regardless of which code path attempts the insert.
CREATE FUNCTION call_transcripts_enforce_consent() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM call_sessions cs JOIN organizations o ON o.id = cs.organization_id
        WHERE cs.id = NEW.call_session_id AND (cs.transcript_opt_out OR NOT o.store_transcripts)
    ) THEN
        RETURN NULL;
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER call_transcripts_consent
    BEFORE INSERT ON call_transcripts
    FOR EACH ROW EXECUTE FUNCTION call_transcripts_enforce_consent();

-- Setting the opt-out flag deletes stored lines in the same transaction.
CREATE FUNCTION call_sessions_apply_transcript_opt_out() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM call_transcripts WHERE call_session_id = NEW.id;
    RETURN NEW;
END $$;

CREATE TRIGGER call_sessions_transcript_opt_out
    AFTER UPDATE OF transcript_opt_out ON call_sessions
    FOR EACH ROW WHEN (NEW.transcript_opt_out AND NOT OLD.transcript_opt_out)
    EXECUTE FUNCTION call_sessions_apply_transcript_opt_out();

-- Opt-out can never be reverted.
CREATE FUNCTION call_sessions_keep_opt_out() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.transcript_opt_out AND NOT NEW.transcript_opt_out THEN
        NEW.transcript_opt_out := true;
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER call_sessions_opt_out_sticky
    BEFORE UPDATE OF transcript_opt_out ON call_sessions
    FOR EACH ROW EXECUTE FUNCTION call_sessions_keep_opt_out();
