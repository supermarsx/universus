-- What else the anti-cheat rules look at (ANT-004, ANT-005): what goes from one
-- account to another on other ways than a transport, and how the requests of an
-- account follow each other. All that these rules find is for a person to judge.

-- Derived once from battles, trades, treasuries, depots and flights, so that the
-- rules do not read those again and again. No names, no places, no texts.
CREATE TABLE IF NOT EXISTS antiabuse_passages (
    from_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    to_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    way VARCHAR(20) NOT NULL CHECK (way IN ('transport', 'trade', 'treasury', 'depot',
        'hopeless_attack', 'left_to_be_taken', 'debris_left', 'joint_attack')),
    at TIMESTAMPTZ NOT NULL,
    -- In units of the reference price of the market.
    value BIGINT NOT NULL CHECK (value > 0),
    -- The combat report, without a reference: it may be deleted earlier. 0 for none.
    battle_id BIGINT NOT NULL DEFAULT 0 CHECK (battle_id >= 0),
    CHECK (from_id <> to_id),
    PRIMARY KEY (from_id, to_id, way, at, battle_id)
);
CREATE INDEX IF NOT EXISTS idx_antiabuse_passages_from ON antiabuse_passages (from_id, at);
CREATE INDEX IF NOT EXISTS idx_antiabuse_passages_to ON antiabuse_passages (to_id, at);
CREATE INDEX IF NOT EXISTS idx_antiabuse_passages_time ON antiabuse_passages (at);
COMMENT ON TABLE antiabuse_passages IS
    'Personal data: what one account passed to another, by value. For staff only, through findings. Deleted after 180 days.';

-- Counts of a day, of requests from the site only. What an assistant does through
-- MCP does not come here (MCP-022). No addresses, no browsers, no contents.
CREATE TABLE IF NOT EXISTS antiabuse_request_days (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    day DATE NOT NULL,
    orders BIGINT NOT NULL DEFAULT 0 CHECK (orders >= 0),
    -- One bit for each kind of order, and for each kind whose page was opened.
    ordered INTEGER NOT NULL DEFAULT 0 CHECK (ordered >= 0),
    opened INTEGER NOT NULL DEFAULT 0 CHECK (opened >= 0),
    -- Orders faster after the data of the page than a person can read.
    prompt BIGINT NOT NULL DEFAULT 0 CHECK (prompt >= 0),
    -- Orders refused because no page of the game sends anything like them.
    malformed BIGINT NOT NULL DEFAULT 0 CHECK (malformed >= 0),
    PRIMARY KEY (user_id, day)
);
CREATE INDEX IF NOT EXISTS idx_antiabuse_request_days_day ON antiabuse_request_days (day);
COMMENT ON TABLE antiabuse_request_days IS
    'Personal data: how many orders an account gave on a day and how. For staff only, through findings. Deleted after 180 days.';

-- Whether an assistant sent a fleet, as mcp_commands says. The id alone says
-- nothing: anybody can write that into a request.
CREATE OR REPLACE FUNCTION sent_by_assistant(p_user_id INTEGER, p_command_id TEXT)
RETURNS BOOLEAN
LANGUAGE sql
STABLE
AS $$
    SELECT starts_with(p_command_id, 'mcp-') AND EXISTS (
        SELECT 1 FROM mcp_commands
        WHERE user_id = p_user_id AND command_id = substr(p_command_id, 5))
$$;

-- None of the new rules bans before a person has confirmed the finding.
CREATE OR REPLACE FUNCTION antiabuse_rules_need_confirmation()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.rule_key IN ('pushing', 'one_sided_trade', 'alliance_treasury', 'arranged_battles',
                        'joint_attacks', 'detours', 'hidden_automation')
       AND (NEW.strong_evidence OR NEW.action IN ('temporary_ban', 'permanent_ban')) THEN
        RAISE EXCEPTION 'needs_confirmation: the rule % cannot ban by itself, a person has to confirm each finding first', NEW.rule_key
            USING ERRCODE = 'check_violation',
                  CONSTRAINT = 'antiabuse_rules_need_confirmation',
                  TABLE = 'antiabuse_rule_versions';
    END IF;
    RETURN NEW;
END $$;
