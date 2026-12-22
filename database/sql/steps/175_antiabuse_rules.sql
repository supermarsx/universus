-- Anti-cheat rules as staff have set them (ANT-004). A rule without a row works
-- with the defaults of the program. Every change is a new version, so that a
-- finding or a ban can be read with the rule of its day.
CREATE TABLE IF NOT EXISTS antiabuse_rule_versions (
    rule_key VARCHAR(100) NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    mode VARCHAR(10) NOT NULL CHECK (mode IN ('off', 'observe', 'active')),
    action VARCHAR(20) NOT NULL
        CHECK (action IN ('note', 'flag', 'temporary_ban', 'permanent_ban')),
    severity INTEGER NOT NULL CHECK (severity BETWEEN 1 AND 5),
    window_hours INTEGER NOT NULL CHECK (window_hours BETWEEN 1 AND 4320),
    ban_hours INTEGER CHECK (ban_hours BETWEEN 1 AND 8760),
    params JSONB NOT NULL CHECK (jsonb_typeof(params) = 'object'),
    -- Back to the defaults; a later program may have others.
    is_reset BOOLEAN NOT NULL DEFAULT FALSE,
    changed_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    reason VARCHAR(500) NOT NULL,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (rule_key, version),
    CHECK ((action = 'temporary_ban') = (ban_hours IS NOT NULL)),
    -- ANT-007: whatever the program does, a shared address never bans.
    CHECK (rule_key <> 'shared_access' OR (action IN ('note', 'flag') AND severity <= 2))
);
CREATE INDEX IF NOT EXISTS idx_antiabuse_rule_versions_changed_by
    ON antiabuse_rule_versions (changed_by) WHERE changed_by IS NOT NULL;
