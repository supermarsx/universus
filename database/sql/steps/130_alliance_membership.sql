-- Migration 130: alliances that players can found, join, run and leave
--
-- Until now no service wrote these tables, and until step 105 none could write
-- alliance_members. Data from elsewhere is made consistent first.
--
-- A disbanded alliance keeps its row, so that finished wars keep both sides.
-- Its name and tag are free again, which the old unique constraints prevented.

-- An erased account belongs to no alliance. Its alliance goes to the
-- longest-serving member of the highest rank.
DELETE FROM alliance_members AS member
USING users AS account
WHERE account.id = member.user_id AND account.privacy_erased_at IS NOT NULL;
UPDATE alliances AS alliance
SET founder_id = successor.user_id
FROM (
    SELECT DISTINCT ON (member.alliance_id) member.alliance_id, member.user_id
    FROM alliance_members AS member
    ORDER BY member.alliance_id, member.rank, member.joined_at NULLS LAST, member.user_id
) AS successor, users AS founder
WHERE successor.alliance_id = alliance.id AND founder.id = alliance.founder_id
  AND founder.privacy_erased_at IS NOT NULL;

-- One alliance per player: keep the one the account shows, then the oldest.
DELETE FROM alliance_members AS member
USING (
    SELECT candidate.alliance_id, candidate.user_id,
           ROW_NUMBER() OVER (
               PARTITION BY candidate.user_id
               ORDER BY (candidate.alliance_id = account.alliance_id) DESC NULLS LAST,
                        candidate.joined_at NULLS LAST, candidate.alliance_id
           ) AS position
    FROM alliance_members AS candidate
    JOIN users AS account ON account.id = candidate.user_id
) AS ranked
WHERE ranked.position > 1
  AND member.alliance_id = ranked.alliance_id
  AND member.user_id = ranked.user_id;

-- The founder of record is a member with the rank of founder, and the only one.
INSERT INTO alliance_members (alliance_id, user_id, role, rank)
SELECT DISTINCT ON (alliance.founder_id) alliance.id, alliance.founder_id, 'founder', 'founder'
FROM alliances AS alliance
JOIN users AS founder ON founder.id = alliance.founder_id
WHERE alliance.disbanded_at IS NULL AND founder.privacy_erased_at IS NULL
  AND NOT EXISTS (
      SELECT 1 FROM alliance_members AS member WHERE member.user_id = alliance.founder_id
  )
ORDER BY alliance.founder_id, alliance.id;
UPDATE alliance_members AS member
SET rank = 'leader', role = 'leader'
FROM alliances AS alliance
WHERE alliance.id = member.alliance_id AND member.rank = 'founder'
  AND member.user_id <> alliance.founder_id;
UPDATE alliance_members AS member
SET rank = 'founder', role = 'founder'
FROM alliances AS alliance
WHERE alliance.id = member.alliance_id AND member.rank <> 'founder'
  AND member.user_id = alliance.founder_id;
-- What is left without its founder cannot be run by anyone.
UPDATE alliances AS alliance
SET disbanded_at = CURRENT_TIMESTAMP
WHERE alliance.disbanded_at IS NULL
  AND NOT EXISTS (
      SELECT 1 FROM alliance_members AS member
      WHERE member.alliance_id = alliance.id AND member.user_id = alliance.founder_id
  );
DELETE FROM alliance_members AS member
USING alliances AS alliance
WHERE alliance.id = member.alliance_id AND alliance.disbanded_at IS NOT NULL;

UPDATE alliance_members SET joined_at = CURRENT_TIMESTAMP WHERE joined_at IS NULL;
ALTER TABLE alliance_members ALTER COLUMN joined_at SET NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS alliance_members_one_alliance
    ON alliance_members (user_id);
CREATE UNIQUE INDEX IF NOT EXISTS alliance_members_one_founder
    ON alliance_members (alliance_id) WHERE rank = 'founder';

UPDATE users AS account
SET alliance_id = (
    SELECT member.alliance_id FROM alliance_members AS member
    WHERE member.user_id = account.id
)
WHERE account.alliance_id IS DISTINCT FROM (
    SELECT member.alliance_id FROM alliance_members AS member
    WHERE member.user_id = account.id
);

-- Names and tags are unique without regard to case. A later duplicate gets its
-- number appended.
UPDATE alliances AS alliance
SET tag = left(alliance.tag, 9 - length(alliance.id::TEXT)) || '-' || alliance.id
WHERE alliance.disbanded_at IS NULL AND EXISTS (
    SELECT 1 FROM alliances AS other
    WHERE other.disbanded_at IS NULL AND lower(other.tag) = lower(alliance.tag)
      AND other.id < alliance.id
);
UPDATE alliances AS alliance
SET name = left(alliance.name, 80) || ' ' || alliance.id
WHERE alliance.disbanded_at IS NULL AND EXISTS (
    SELECT 1 FROM alliances AS other
    WHERE other.disbanded_at IS NULL AND lower(other.name) = lower(alliance.name)
      AND other.id < alliance.id
);
ALTER TABLE alliances DROP CONSTRAINT IF EXISTS alliances_name_key;
ALTER TABLE alliances DROP CONSTRAINT IF EXISTS alliances_tag_key;
CREATE UNIQUE INDEX IF NOT EXISTS alliances_live_name
    ON alliances (lower(name)) WHERE disbanded_at IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS alliances_live_tag
    ON alliances (lower(tag)) WHERE disbanded_at IS NULL;

ALTER TABLE alliances
    ADD COLUMN IF NOT EXISTS logo_preset VARCHAR(30) NOT NULL DEFAULT 'star';
UPDATE alliances SET is_recruiting = TRUE WHERE is_recruiting IS NULL;
ALTER TABLE alliances ALTER COLUMN is_recruiting SET NOT NULL;
COMMENT ON COLUMN alliances.is_recruiting IS 'Whether players can send applications';

CREATE TABLE IF NOT EXISTS alliance_logos (
    alliance_id INTEGER PRIMARY KEY REFERENCES alliances(id) ON DELETE CASCADE,
    content_type VARCHAR(20) NOT NULL CHECK (content_type IN ('image/png', 'image/webp')),
    image BYTEA NOT NULL CHECK (octet_length(image) BETWEEN 1 AND 262144),
    uploaded_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    uploaded_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- One row for each application. The old constraint allowed a player to be
-- refused by an alliance only once.
ALTER TABLE alliance_applications
    DROP CONSTRAINT IF EXISTS alliance_applications_alliance_id_user_id_status_key;
UPDATE alliance_applications SET status = 'withdrawn'
WHERE status IS NULL OR status NOT IN ('pending', 'accepted', 'rejected');
UPDATE alliance_applications SET message = left(message, 1000) WHERE length(message) > 1000;
UPDATE alliance_applications AS application SET status = 'withdrawn'
FROM users AS account
WHERE account.id = application.user_id AND account.alliance_id IS NOT NULL
  AND application.status = 'pending';
ALTER TABLE alliance_applications
    ALTER COLUMN status SET NOT NULL,
    ADD CONSTRAINT alliance_applications_status_check
        CHECK (status IN ('pending', 'accepted', 'rejected', 'withdrawn')),
    ADD CONSTRAINT alliance_applications_message_check
        CHECK (char_length(message) <= 1000);
CREATE UNIQUE INDEX IF NOT EXISTS alliance_applications_one_pending
    ON alliance_applications (alliance_id, user_id) WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_alliance_applications_user
    ON alliance_applications (user_id, status);

CREATE TABLE IF NOT EXISTS alliance_invitations (
    id SERIAL PRIMARY KEY,
    alliance_id INTEGER NOT NULL REFERENCES alliances(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    invited_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    status VARCHAR(20) NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'accepted', 'declined', 'withdrawn')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL DEFAULT now() + INTERVAL '7 days',
    answered_at TIMESTAMPTZ
);
CREATE UNIQUE INDEX IF NOT EXISTS alliance_invitations_one_pending
    ON alliance_invitations (alliance_id, user_id) WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_alliance_invitations_user
    ON alliance_invitations (user_id, status);

-- The text of a circular is only in the inboxes. This row makes a repeated
-- request harmless.
CREATE TABLE IF NOT EXISTS alliance_circulars (
    id SERIAL PRIMARY KEY,
    alliance_id INTEGER NOT NULL REFERENCES alliances(id) ON DELETE CASCADE,
    sender_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
    command_id VARCHAR(64) NOT NULL,
    recipients INTEGER NOT NULL CHECK (recipients >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (alliance_id, sender_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_alliance_circulars_recent
    ON alliance_circulars (alliance_id, created_at DESC);

INSERT INTO notification_types (type_name, category, description, default_priority, icon) VALUES
    ('alliance_application', 'alliance', 'A player applied to your alliance', 2, 'alliance'),
    ('alliance_membership', 'alliance', 'Your place in an alliance changed', 3, 'alliance'),
    ('alliance_diplomacy', 'alliance', 'War, peace or a pact with another alliance', 3, 'alliance')
ON CONFLICT (type_name) DO NOTHING;

-- Erased, or banned without an end: such an account cannot lead an alliance.
CREATE OR REPLACE FUNCTION account_is_gone_for_good(p_user_id INTEGER)
RETURNS BOOLEAN AS $$
    SELECT account.privacy_erased_at IS NOT NULL
        OR COALESCE(account.account_status, 'active') = 'deleted'
        OR EXISTS (
            SELECT 1 FROM account_suspensions AS suspension
            WHERE suspension.user_id = account.id AND suspension.is_active
              AND suspension.lifted_at IS NULL AND suspension.expires_at IS NULL)
        OR (account.is_banned AND NOT EXISTS (
            SELECT 1 FROM account_suspensions AS suspension
            WHERE suspension.user_id = account.id AND suspension.is_active
              AND suspension.lifted_at IS NULL AND suspension.expires_at > now()))
    FROM users AS account WHERE account.id = p_user_id;
$$ LANGUAGE sql STABLE;
