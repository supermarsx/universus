-- player_events already records achievement progress. Timed notices and
-- optional, once-per-player rewards have their own schedule.
CREATE TABLE IF NOT EXISTS timed_player_events (
    id SERIAL PRIMARY KEY,
    universe_id BIGINT NOT NULL REFERENCES universes(id),
    title TEXT NOT NULL CHECK (char_length(btrim(title)) BETWEEN 1 AND 100),
    message TEXT NOT NULL CHECK (char_length(btrim(message)) BETWEEN 1 AND 2000),
    starts_at TIMESTAMPTZ NOT NULL,
    ends_at TIMESTAMPTZ NOT NULL,
    reward_dm INTEGER NOT NULL CHECK (reward_dm BETWEEN 0 AND 1000),
    player_ids INTEGER[] NOT NULL DEFAULT '{}' CHECK (
        cardinality(player_ids) <= 100 AND array_position(player_ids,NULL) IS NULL),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Actor numbers may refer to another shard, just as on staff_grants.
    created_by INTEGER,
    approved_by INTEGER,
    cancelled_at TIMESTAMPTZ,
    cancelled_by INTEGER,
    CHECK (ends_at > starts_at AND ends_at <= starts_at + interval '720 hours')
);
CREATE INDEX IF NOT EXISTS timed_player_events_universe
    ON timed_player_events(universe_id, starts_at DESC, id DESC);
COMMENT ON COLUMN timed_player_events.player_ids IS
    'Empty targets everyone in this universe. Never clear a targeted audience when removing a recipient.';
-- Ledger kind player_event is already allowed by step 155. Step 164 enforces
-- uniqueness on (user_id, kind, reference), where reference is the event id.
CREATE INDEX IF NOT EXISTS dark_matter_ledger_event_claims
    ON dark_matter_ledger(reference) WHERE kind = 'player_event';
