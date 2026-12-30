-- NULL keeps the existing overview preview without an advance feed notice.
-- Audience, activation, cancellation and the reward window stay on the event.
ALTER TABLE timed_player_events ADD COLUMN IF NOT EXISTS announce_at TIMESTAMPTZ
    CHECK (announce_at IS NULL OR announce_at < starts_at);
