-- One appeal for each ban (ANT-010 to ANT-012).
CREATE TABLE IF NOT EXISTS ban_appeals (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    ban_id INTEGER NOT NULL UNIQUE REFERENCES account_suspensions (id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    universe_id BIGINT NOT NULL REFERENCES universes (id) ON DELETE RESTRICT,
    -- NULL after erasure.
    appeal_text VARCHAR(2000),
    status VARCHAR(10) NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'accepted', 'rejected')),
    filed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    decided_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    -- The player reads it.
    decision_reason VARCHAR(500),
    decided_at TIMESTAMPTZ,
    CHECK ((status = 'open') = (decided_at IS NULL)),
    CHECK ((status = 'open') = (decision_reason IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_ban_appeals_queue ON ban_appeals (universe_id, status, id);
CREATE INDEX IF NOT EXISTS idx_ban_appeals_user ON ban_appeals (user_id);
CREATE INDEX IF NOT EXISTS idx_ban_appeals_decided_by
    ON ban_appeals (decided_by) WHERE decided_by IS NOT NULL;
COMMENT ON TABLE ban_appeals IS 'Personal data: what a banned player wrote.';
