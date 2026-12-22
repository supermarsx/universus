-- Looking at the game as a player (ACT-011, ACT-012).
--
-- Deliberately not a row of auth_sessions: every service asks that table whether
-- a session is live, so all of them refuse such a token unless they were told
-- how to treat it. Only the API gateway was, and only for a list of reads.
CREATE TABLE IF NOT EXISTS staff_views (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    view_id TEXT NOT NULL UNIQUE CHECK (view_id ~ '^view\.[A-Za-z0-9_-]{20,}$'),
    universe_id BIGINT NOT NULL REFERENCES universes (id) ON DELETE RESTRICT,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    staff_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- The view ends with the admin session it was opened from.
    staff_session_id TEXT NOT NULL,
    -- Digest of the code that opens the view in the game once.
    code_digest BYTEA CHECK (octet_length(code_digest) = 32),
    code_expires_at TIMESTAMPTZ,
    opened_at TIMESTAMPTZ,
    reason VARCHAR(500) NOT NULL CHECK (char_length(BTRIM(reason)) > 0),
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ends_at TIMESTAMPTZ NOT NULL,
    ended_at TIMESTAMPTZ,
    player_told_at TIMESTAMPTZ,
    CHECK (user_id <> staff_id),
    CHECK (ends_at > started_at AND ends_at <= started_at + INTERVAL '15 minutes')
);
CREATE INDEX IF NOT EXISTS idx_staff_views_user ON staff_views (user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_staff_views_staff ON staff_views (staff_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_staff_views_code ON staff_views (code_digest) WHERE code_digest IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_staff_views_untold ON staff_views (ends_at) WHERE player_told_at IS NULL;
