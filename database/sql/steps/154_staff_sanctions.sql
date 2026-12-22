-- Bans, warnings and the reports queue (ACT-002 to ACT-005, ACT-010, ACT-017).
--
-- Bans are rows of account_suspensions, which flights, alliances, the market and
-- the export read already. users.is_banned is TRUE while one is in force. It is
-- put back when a ban's time is over: by the login of that player, or by the
-- scheduler for everyone else.

ALTER TABLE account_suspensions
    ALTER COLUMN reason TYPE VARCHAR(500),
    -- NULL for a ban by rule or by the host.
    ALTER COLUMN suspended_by DROP NOT NULL,
    ADD COLUMN IF NOT EXISTS lift_reason VARCHAR(500),
    -- The rule that banned, with its version and what it saw (ANT-006).
    ADD COLUMN IF NOT EXISTS rule_key VARCHAR(100),
    ADD COLUMN IF NOT EXISTS rule_version INTEGER,
    ADD COLUMN IF NOT EXISTS evidence JSONB,
    ADD COLUMN IF NOT EXISTS case_id BIGINT REFERENCES moderation_cases (id) ON DELETE SET NULL,
    -- The ban put the planets at rest (ACT-004), so its end wakes them. FALSE if
    -- the player was in vacation already.
    ADD COLUMN IF NOT EXISTS paused_play BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS ended_by TEXT;
ALTER TABLE account_suspensions
    ADD CONSTRAINT account_suspensions_ended_by_check
    CHECK (ended_by IS NULL OR ended_by IN ('staff', 'time', 'replaced'));
CREATE INDEX IF NOT EXISTS idx_account_suspensions_running
    ON account_suspensions (expires_at)
    WHERE is_active AND lifted_at IS NULL AND expires_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_account_suspensions_case
    ON account_suspensions (case_id) WHERE case_id IS NOT NULL;

-- One warning per row, with the case it belongs to.
ALTER TABLE user_blocks
    ADD COLUMN IF NOT EXISTS case_id BIGINT REFERENCES moderation_cases (id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_user_blocks_case ON user_blocks (case_id) WHERE case_id IS NOT NULL;

ALTER TABLE moderation_cases
    ADD COLUMN IF NOT EXISTS assigned_to INTEGER REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS assigned_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS decision VARCHAR(20),
    ADD COLUMN IF NOT EXISTS decision_reason VARCHAR(500),
    ADD COLUMN IF NOT EXISTS decided_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS decided_at TIMESTAMPTZ;
ALTER TABLE moderation_cases
    ADD CONSTRAINT moderation_cases_decision_check
    CHECK (decision IS NULL OR decision IN ('no_action', 'warned', 'muted', 'banned', 'removed'));
CREATE INDEX IF NOT EXISTS idx_moderation_cases_assigned
    ON moderation_cases (assigned_to) WHERE assigned_to IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_moderation_cases_decided_by
    ON moderation_cases (decided_by) WHERE decided_by IS NOT NULL;

CREATE TABLE IF NOT EXISTS moderation_case_notes (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    case_id BIGINT NOT NULL REFERENCES moderation_cases (id) ON DELETE CASCADE,
    author_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    note VARCHAR(2000) NOT NULL CHECK (char_length(BTRIM(note)) > 0),
    written_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_moderation_case_notes_case ON moderation_case_notes (case_id, id);
CREATE INDEX IF NOT EXISTS idx_moderation_case_notes_author ON moderation_case_notes (author_id);

-- Cannot be switched off (NOT-004). The event is in the metadata.
INSERT INTO notification_types
    (type_name, category, description, default_priority, icon, is_mandatory)
VALUES
    ('staff_action', 'system', 'The staff changed or looked at something of yours', 4, 'alert', TRUE)
ON CONFLICT (type_name) DO UPDATE SET is_mandatory = EXCLUDED.is_mandatory;

-- Email address, sign-ins and devices are not for everyone who may look a player up.
INSERT INTO permissions (name, description) VALUES
    ('user:personal', 'See the email address and sign-ins of a player')
ON CONFLICT (name) DO NOTHING;
-- Finance has to find the player whose Dark Matter it adjusts (ACT-007).
INSERT INTO role_permissions (role_id, permission_id)
SELECT roles.id, permissions.id
FROM (VALUES
    ('super_game_master', 'user:personal'), ('support', 'user:personal'),
    ('finance', 'user:read')
) AS wanted (role_name, permission_name)
JOIN roles ON roles.name = wanted.role_name
JOIN permissions ON permissions.name = wanted.permission_name
ON CONFLICT DO NOTHING;

-- Whether p_actor stands above p_target: everything the target may do anywhere
-- as staff, the actor may do in this universe, and more. An account without a
-- role is below all staff. Roles of a banned account still count, or it could
-- be unbanned by somebody below it.
CREATE OR REPLACE FUNCTION staff_outranks(p_actor INTEGER, p_target INTEGER, p_universe_id BIGINT)
RETURNS BOOLEAN
LANGUAGE sql STABLE
AS $$
    WITH theirs AS (
        SELECT DISTINCT permissions.name::TEXT AS name
        FROM staff_role_grants AS held
        JOIN role_permissions ON role_permissions.role_id = held.role_id
        JOIN permissions ON permissions.id = role_permissions.permission_id
        WHERE held.user_id = p_target
          AND (held.expires_at IS NULL OR held.expires_at > now())
    ), mine AS (
        SELECT unnest(staff_permissions(p_actor, p_universe_id)) AS name
    )
    SELECT NOT EXISTS (SELECT 1 FROM theirs)
        OR (NOT EXISTS (SELECT 1 FROM theirs WHERE name = '*')
            AND (EXISTS (SELECT 1 FROM mine WHERE name = '*')
                 OR (NOT EXISTS (SELECT 1 FROM theirs WHERE name NOT IN (SELECT name FROM mine))
                     AND EXISTS (SELECT 1 FROM mine WHERE name NOT IN (SELECT name FROM theirs)))))
$$;

-- A ban by rule has no person behind it.
ALTER TABLE staff_audit_log DROP CONSTRAINT IF EXISTS staff_audit_log_source_check;
ALTER TABLE staff_audit_log ADD CONSTRAINT staff_audit_log_source_check
    CHECK (source IN ('admin', 'host', 'database', 'mcp', 'rule', 'provider'));
