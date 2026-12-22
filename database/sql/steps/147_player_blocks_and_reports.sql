-- Migration 147: one rule for player blocks, and what players report to moderators

-- Old rows that break these rules stay; new ones are refused.
ALTER TABLE player_blocks
    ADD CONSTRAINT player_blocks_not_self_check CHECK (user_id <> blocked_user_id) NOT VALID,
    ADD CONSTRAINT player_blocks_reason_check CHECK (char_length(reason) <= 200) NOT VALID;

-- Whether p_owner has blocked p_other for 'messages', 'chat' or 'invitations'
-- (alliance, trade and joint attack). There is no narrower block for invitations,
-- so only a block for everything covers them.
CREATE OR REPLACE FUNCTION player_has_blocked(p_owner INTEGER, p_other INTEGER, p_area TEXT)
RETURNS BOOLEAN AS $$
    SELECT EXISTS (
        SELECT 1 FROM player_blocks AS block
        WHERE block.user_id = p_owner AND block.blocked_user_id = p_other
          AND block.block_scope IN ('all', p_area)
          AND (block.expires_at IS NULL OR block.expires_at > LOCALTIMESTAMP)
    );
$$ LANGUAGE sql STABLE;

-- One case for each reported item, however many players report it (MSG-007).
-- subject_id is the id of the message, chat line, player or alliance, or of the
-- circular, which is one item in many inboxes.
CREATE TABLE IF NOT EXISTS moderation_cases (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE RESTRICT,
    subject_kind VARCHAR(20) NOT NULL CHECK (subject_kind IN
        ('private_message', 'alliance_circular', 'chat_line', 'player_name', 'alliance_text')),
    subject_id BIGINT NOT NULL,
    accused_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
    status VARCHAR(10) NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'closed')),
    opened_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_reported_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at TIMESTAMPTZ,
    UNIQUE (subject_kind, subject_id),
    CHECK ((status = 'closed') = (closed_at IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_moderation_cases_queue
    ON moderation_cases (universe_id, status, last_reported_at DESC);
CREATE INDEX IF NOT EXISTS idx_moderation_cases_accused ON moderation_cases (accused_id);

CREATE TABLE IF NOT EXISTS moderation_reports (
    case_id BIGINT NOT NULL REFERENCES moderation_cases(id) ON DELETE CASCADE,
    reporter_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    reason VARCHAR(20) NOT NULL
        CHECK (reason IN ('insult', 'harassment', 'spam', 'illegal', 'real_money', 'other')),
    note VARCHAR(500),
    -- Public text as the reporter saw it, because its author can change it. Never
    -- the text of a private message: that is reached through the table below.
    reported_text TEXT,
    reported_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (case_id, reporter_id)
);
CREATE INDEX IF NOT EXISTS idx_moderation_reports_reporter
    ON moderation_reports (reporter_id, reported_at DESC);

-- The private messages a case opens to moderators (MSG-006), and no others.
CREATE TABLE IF NOT EXISTS moderation_case_messages (
    case_id BIGINT NOT NULL REFERENCES moderation_cases(id) ON DELETE CASCADE,
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    is_context BOOLEAN NOT NULL,
    PRIMARY KEY (case_id, message_id)
);
CREATE INDEX IF NOT EXISTS idx_moderation_case_messages_message
    ON moderation_case_messages (message_id);

-- Who read reported messages, and when.
CREATE TABLE IF NOT EXISTS moderation_case_openings (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    case_id BIGINT NOT NULL REFERENCES moderation_cases(id) ON DELETE CASCADE,
    opened_by INTEGER NOT NULL,
    opened_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_moderation_case_openings_case
    ON moderation_case_openings (case_id, opened_at DESC);

-- Erasure of an account also ends its blocks and removes what these tables hold
-- in words by it or about it. Its messages are deleted by the erasure job.
CREATE OR REPLACE FUNCTION users_erase_blocks_and_reports()
RETURNS TRIGGER AS $$
BEGIN
    DELETE FROM player_blocks WHERE user_id = NEW.id OR blocked_user_id = NEW.id;
    UPDATE moderation_reports SET note = NULL
    WHERE reporter_id = NEW.id AND note IS NOT NULL;
    UPDATE moderation_reports AS report SET reported_text = NULL, note = NULL
    FROM moderation_cases AS moderation_case
    WHERE moderation_case.id = report.case_id AND moderation_case.accused_id = NEW.id;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS users_erase_blocks_and_reports ON users;
CREATE TRIGGER users_erase_blocks_and_reports
AFTER UPDATE OF privacy_erased_at ON users
FOR EACH ROW
WHEN (OLD.privacy_erased_at IS NULL AND NEW.privacy_erased_at IS NOT NULL)
EXECUTE FUNCTION users_erase_blocks_and_reports();
