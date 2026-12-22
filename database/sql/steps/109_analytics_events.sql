-- Migration 109: analytics events that can be delivered twice, and withdrawal
-- of consent.

-- Older binaries added a column `properties` that copied event_properties.
-- Erasure never cleared the copy, so it goes. A binary that ran before step 39
-- created the whole table with its own column types; those become the types of
-- step 39.
DO $$
DECLARE
    user_id_type TEXT;
BEGIN
    IF EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_schema = current_schema()
          AND table_name = 'analytics_events' AND column_name = 'properties'
    ) THEN
        UPDATE analytics_events
        SET event_properties = properties
        WHERE event_properties IS NULL AND properties IS NOT NULL
          AND user_id IS NOT NULL;
        ALTER TABLE analytics_events DROP COLUMN properties;
    END IF;

    SELECT data_type INTO user_id_type FROM information_schema.columns
    WHERE table_schema = current_schema()
      AND table_name = 'analytics_events' AND column_name = 'user_id';
    IF user_id_type = 'bigint' THEN
        UPDATE analytics_events SET user_id = NULL
        WHERE user_id IS NOT NULL
          AND NOT EXISTS (SELECT 1 FROM users WHERE users.id = analytics_events.user_id);
        ALTER TABLE analytics_events
            ALTER COLUMN user_id TYPE INTEGER,
            ALTER COLUMN event_type TYPE VARCHAR(100) USING left(event_type, 100),
            ALTER COLUMN event_properties SET DEFAULT '{}'::jsonb,
            ALTER COLUMN created_at DROP NOT NULL,
            ALTER COLUMN session_id TYPE UUID USING CASE
                WHEN session_id ~* '^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$'
                THEN session_id::UUID END,
            ALTER COLUMN ip_address TYPE INET USING CASE
                WHEN ip_address ~ '^((25[0-5]|2[0-4][0-9]|1?[0-9]?[0-9])(\.(?!$)|$)){4}$'
                THEN ip_address::INET END,
            ADD CONSTRAINT analytics_events_user_id_fkey
                FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL;
    END IF;
END;
$$;

-- Given by the producer. The broker may deliver an event twice, and the API
-- writes an event itself when the broker does not confirm it in time.
ALTER TABLE analytics_events ADD COLUMN IF NOT EXISTS event_id UUID;
CREATE UNIQUE INDEX IF NOT EXISTS idx_analytics_events_event_id
    ON analytics_events (event_id);
CREATE INDEX IF NOT EXISTS idx_analytics_events_user
    ON analytics_events (user_id) WHERE user_id IS NOT NULL;

COMMENT ON COLUMN analytics_events.session_id IS 'Not written any more';
COMMENT ON COLUMN analytics_events.user_agent IS 'Not written any more';
COMMENT ON COLUMN analytics_events.ip_address IS 'Not written any more';

-- Withdrawing consent for analytics detaches what was collected under it, in
-- the same transaction and in the same way as erasure does. Like erasure, it
-- leaves the records of an account under legal hold alone (PRV-014); retention
-- deletes them after the hold.
CREATE OR REPLACE FUNCTION analytics_forget_after_withdrawal()
RETURNS TRIGGER AS $$
BEGIN
    UPDATE analytics_events
    SET user_id = NULL, session_id = NULL, ip_address = NULL,
        user_agent = NULL, event_properties = '{}'::jsonb
    WHERE user_id = NEW.user_id
      AND NOT EXISTS (
          SELECT 1 FROM gdpr_requests
          WHERE gdpr_requests.universe_id = NEW.universe_id
            AND gdpr_requests.user_id = NEW.user_id
            AND gdpr_requests.legal_hold_active
      );
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS privacy_consent_analytics_withdrawal ON privacy_consents;
CREATE TRIGGER privacy_consent_analytics_withdrawal
    AFTER INSERT OR UPDATE ON privacy_consents
    FOR EACH ROW
    WHEN (NEW.purpose = 'analytics' AND NEW.status <> 'granted')
    EXECUTE FUNCTION analytics_forget_after_withdrawal();
