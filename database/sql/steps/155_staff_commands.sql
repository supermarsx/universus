-- One request of a staff member acts once, however often it is sent. The row is
-- written in the transaction of the action and holds its answer.
CREATE TABLE IF NOT EXISTS staff_commands (
    actor_user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    command_id VARCHAR(64) NOT NULL CHECK (char_length(command_id) BETWEEN 8 AND 64),
    action TEXT NOT NULL,
    -- The same id with another content is refused.
    fingerprint BYTEA NOT NULL CHECK (octet_length(fingerprint) = 32),
    answer JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (actor_user_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_staff_commands_time ON staff_commands (created_at);

-- Every change of Dark Matter made on purpose, with the balance after it
-- (ACT-007). Purchases, refunds and spending belong here as well.
CREATE TABLE IF NOT EXISTS dark_matter_ledger (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL REFERENCES universes (id) ON DELETE RESTRICT,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    amount INTEGER NOT NULL CHECK (amount <> 0),
    balance_after INTEGER NOT NULL CHECK (balance_after >= 0),
    kind TEXT NOT NULL CHECK (kind ~ '^[a-z][a-z_]{1,29}$'),
    reason VARCHAR(500),
    -- For 'staff_adjustment'.
    staff_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_dark_matter_ledger_user ON dark_matter_ledger (user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_dark_matter_ledger_staff
    ON dark_matter_ledger (staff_id) WHERE staff_id IS NOT NULL;
