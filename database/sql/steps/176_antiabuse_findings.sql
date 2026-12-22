-- What the anti-cheat rules look at and what they found (ANT-001 to ANT-013).

-- On which days an account was used from which network and browser. Both are
-- keyed digests, as in auth_sessions, where the next sign-in overwrites them.
CREATE TABLE IF NOT EXISTS antiabuse_access (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    universe_id BIGINT NOT NULL REFERENCES universes (id) ON DELETE RESTRICT,
    day DATE NOT NULL,
    network_digest BYTEA NOT NULL CHECK (octet_length(network_digest) = 32),
    -- Empty if the browser did not say what it is.
    device_digest BYTEA NOT NULL CHECK (octet_length(device_digest) IN (0, 32)),
    PRIMARY KEY (user_id, day, network_digest, device_digest)
);
CREATE INDEX IF NOT EXISTS idx_antiabuse_access_network
    ON antiabuse_access (network_digest, day);
CREATE INDEX IF NOT EXISTS idx_antiabuse_access_day ON antiabuse_access (day);
COMMENT ON TABLE antiabuse_access IS
    'Personal data: keyed digests of networks and browsers. Deleted when the rule no longer needs them, after 180 days at the latest.';
CREATE INDEX IF NOT EXISTS idx_auth_sessions_last_used ON auth_sessions (last_used_at);

-- Whom a player lives with, by their own word (ANT-008). It counts if the other
-- one says the same. The name is kept as written: whether it exists is not said.
CREATE TABLE IF NOT EXISTS household_declarations (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    universe_id BIGINT NOT NULL REFERENCES universes (id) ON DELETE RESTRICT,
    declared_name VARCHAR(50) NOT NULL
        CHECK (declared_name = lower(btrim(declared_name)) AND declared_name <> ''),
    declared_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, declared_name)
);

-- Cases that a rule opened stand in the queue of the moderators. They are about
-- a player, not about one reported item, so they have numbers of their own.
ALTER TABLE moderation_cases DROP CONSTRAINT IF EXISTS moderation_cases_subject_kind_check;
ALTER TABLE moderation_cases ADD CONSTRAINT moderation_cases_subject_kind_check
    CHECK (subject_kind IN ('private_message', 'alliance_circular', 'chat_line', 'player_name',
                            'alliance_text', 'anticheat'));
CREATE SEQUENCE IF NOT EXISTS antiabuse_case_numbers AS BIGINT;
CREATE UNIQUE INDEX IF NOT EXISTS idx_moderation_cases_one_open_anticheat
    ON moderation_cases (accused_id) WHERE subject_kind = 'anticheat' AND status = 'open';

CREATE TABLE IF NOT EXISTS antiabuse_findings (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL REFERENCES universes (id) ON DELETE RESTRICT,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    other_id INTEGER REFERENCES users (id) ON DELETE CASCADE,
    rule_key VARCHAR(100) NOT NULL,
    -- 0 is the default of the program.
    rule_version INTEGER NOT NULL CHECK (rule_version >= 0),
    severity INTEGER NOT NULL CHECK (severity BETWEEN 1 AND 5),
    action VARCHAR(20) NOT NULL
        CHECK (action IN ('note', 'flag', 'temporary_ban', 'permanent_ban')),
    -- Found while the rule only observed (ANT-019), or about somebody whom no
    -- rule may ban. It has no consequence.
    is_trial BOOLEAN NOT NULL,
    evidence JSONB NOT NULL,
    -- What happened until then is part of this finding and counts in no other.
    covers_until TIMESTAMPTZ NOT NULL,
    case_id BIGINT REFERENCES moderation_cases (id) ON DELETE SET NULL,
    found_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (user_id <> other_id),
    CHECK (rule_key <> 'shared_access' OR (action IN ('note', 'flag') AND severity <= 2))
);
-- Two scans can never record the same thing twice.
CREATE UNIQUE INDEX IF NOT EXISTS idx_antiabuse_findings_once
    ON antiabuse_findings (user_id, rule_key, COALESCE(other_id, 0), covers_until);
CREATE INDEX IF NOT EXISTS idx_antiabuse_findings_other
    ON antiabuse_findings (other_id) WHERE other_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_antiabuse_findings_case
    ON antiabuse_findings (case_id) WHERE case_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_antiabuse_findings_time ON antiabuse_findings (found_at);
COMMENT ON TABLE antiabuse_findings IS
    'Personal data: suspicions about play. For staff only. Deleted after 180 days unless a case about them is open.';

-- The scan reads the latest deliveries and trades of all players.
CREATE INDEX IF NOT EXISTS idx_fleets_transports_resolved
    ON fleets (arrival_resolved_at) WHERE mission_type = 'transport';
CREATE INDEX IF NOT EXISTS idx_market_listings_accepted
    ON market_listings (accepted_at) WHERE accepted_at IS NOT NULL;
