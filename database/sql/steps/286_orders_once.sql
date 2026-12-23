-- Orders that can safely be sent twice (ARC-009).
--
-- An order for a building, research or units, and giving up a colony, may carry a
-- key. The row is written in the transaction of the order, with the answer, so a
-- repeated request gets the first answer again and changes nothing.
CREATE TABLE IF NOT EXISTS gameplay_commands (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    command_id TEXT NOT NULL CHECK (command_id ~ '^[A-Za-z0-9_-]{1,64}$'),
    universe_id BIGINT NOT NULL
        REFERENCES universes (id) ON DELETE CASCADE DEFERRABLE INITIALLY IMMEDIATE,
    -- The same key with another order is refused.
    fingerprint BYTEA NOT NULL CHECK (octet_length(fingerprint) = 32),
    -- Empty only inside the transaction of the order.
    answer JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_gameplay_commands_universe ON gameplay_commands (universe_id);
CREATE INDEX IF NOT EXISTS idx_gameplay_commands_age ON gameplay_commands (created_at);
