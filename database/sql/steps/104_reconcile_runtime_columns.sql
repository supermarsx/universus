-- Migration 104: one schema for fresh databases and those altered at run time
--
-- Old binaries added a column and some indexes to migrated tables, and created
-- universes without its check when they ran before step 50.

ALTER TABLE analytics_events ADD COLUMN IF NOT EXISTS properties JSONB;
-- event_properties is the migrated column. Rows written by a binary that knew
-- only its own column are copied over; '{}' is the default of step 39. Erasure
-- empties event_properties and user_id but never knew the copy, so a row
-- without a user must stay empty: its copy may be erased personal data.
UPDATE analytics_events
SET event_properties = properties
WHERE properties IS NOT NULL
  AND user_id IS NOT NULL
  AND (event_properties IS NULL OR event_properties = '{}'::jsonb);

CREATE INDEX IF NOT EXISTS idx_notifications_user_created
    ON notifications (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_chat_restrictions_expiry
    ON chat_restrictions (expires_at);
CREATE INDEX IF NOT EXISTS idx_chat_restrictions_scope
    ON chat_restrictions (user_id, channel_id, restriction_type);

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'universes'::regclass AND conname = 'universes_speed_check'
    ) THEN
        UPDATE universes SET speed = 1 WHERE speed <= 0;
        ALTER TABLE universes ADD CONSTRAINT universes_speed_check CHECK (speed > 0);
    END IF;
END $$;

-- The services register a server by its URL. host_address and port stay filled.
ALTER TABLE shard_servers ADD COLUMN IF NOT EXISTS endpoint TEXT;
