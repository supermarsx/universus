-- Analytics events name no account (ANA-003). Each player who consents gets a
-- random key; events carry the digest of key and account number. Without the
-- key nobody can say whose events they are, so forgetting a person is deleting
-- one row, also for what a backup or a copy of the events still holds.

CREATE TABLE IF NOT EXISTS analytics_pseudonyms (
    user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    key BYTEA NOT NULL CHECK (octet_length(key) = 32),
    pseudonym BYTEA NOT NULL UNIQUE
        GENERATED ALWAYS AS (sha256(key || int4send(user_id))) STORED,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
COMMENT ON TABLE analytics_pseudonyms IS
    'The only link between a player and their analytics events. Deleted with the consent.';

-- Two UUIDs of version 4 hold 244 random bits.
CREATE OR REPLACE FUNCTION analytics_pseudonym(p_user_id INTEGER)
RETURNS BYTEA
LANGUAGE plpgsql
AS $$
DECLARE
    known BYTEA;
BEGIN
    INSERT INTO analytics_pseudonyms (user_id, key)
    VALUES (p_user_id, sha256(uuid_send(gen_random_uuid()) || uuid_send(gen_random_uuid())))
    ON CONFLICT (user_id) DO NOTHING;
    SELECT pseudonym INTO known FROM analytics_pseudonyms WHERE user_id = p_user_id;
    RETURN known;
END;
$$;

ALTER TABLE analytics_events ADD COLUMN IF NOT EXISTS pseudonym BYTEA;

SELECT analytics_pseudonym(user_id)
FROM (SELECT DISTINCT user_id FROM analytics_events WHERE user_id IS NOT NULL) AS seen;
UPDATE analytics_events AS event
SET pseudonym = person.pseudonym, user_id = NULL, session_id = NULL,
    ip_address = NULL, user_agent = NULL
FROM analytics_pseudonyms AS person
WHERE person.user_id = event.user_id;

CREATE INDEX IF NOT EXISTS idx_analytics_events_pseudonym
    ON analytics_events (pseudonym, created_at);
CREATE INDEX IF NOT EXISTS idx_analytics_events_time ON analytics_events (created_at);

-- An older service, or a mistake in a new one, cannot store the account number.
CREATE OR REPLACE FUNCTION analytics_events_name_nobody()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.user_id IS NOT NULL THEN
        NEW.pseudonym := analytics_pseudonym(NEW.user_id);
        NEW.user_id := NULL;
    END IF;
    RETURN NEW;
END;
$$;
DROP TRIGGER IF EXISTS analytics_events_name_nobody ON analytics_events;
CREATE TRIGGER analytics_events_name_nobody BEFORE INSERT OR UPDATE OF user_id ON analytics_events
    FOR EACH ROW WHEN (NEW.user_id IS NOT NULL) EXECUTE FUNCTION analytics_events_name_nobody();

CREATE OR REPLACE FUNCTION analytics_forget_person(p_user_id INTEGER)
RETURNS BIGINT
LANGUAGE plpgsql
AS $$
DECLARE
    detached BIGINT;
BEGIN
    UPDATE analytics_events
    SET pseudonym = NULL, session_id = NULL, ip_address = NULL,
        user_agent = NULL, event_properties = '{}'::jsonb
    WHERE pseudonym = (SELECT pseudonym FROM analytics_pseudonyms WHERE user_id = p_user_id);
    GET DIAGNOSTICS detached = ROW_COUNT;
    DELETE FROM analytics_pseudonyms WHERE user_id = p_user_id;
    RETURN detached;
END;
$$;

CREATE OR REPLACE FUNCTION analytics_forget_after_withdrawal()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NOT privacy_subject_has_active_legal_hold(NEW.universe_id, NEW.user_id) THEN
        PERFORM analytics_forget_person(NEW.user_id);
    END IF;
    RETURN NULL;
END;
$$;
