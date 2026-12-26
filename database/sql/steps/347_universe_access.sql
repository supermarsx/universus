-- An online universe switches from advance signup to live registration on
-- the database clock. A null launch preserves the original immediate opening.
ALTER TABLE universes
    ADD COLUMN IF NOT EXISTS launch_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS preregistration_open BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS invitation_only BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS show_selector_when_single BOOLEAN NOT NULL DEFAULT TRUE;

CREATE TABLE IF NOT EXISTS universe_invitations (
    id BIGSERIAL PRIMARY KEY,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE CASCADE,
    token_hash BYTEA NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    expires_at TIMESTAMPTZ NOT NULL,
    max_uses INTEGER NOT NULL CHECK (max_uses BETWEEN 1 AND 10000),
    uses INTEGER NOT NULL DEFAULT 0 CHECK (uses BETWEEN 0 AND max_uses),
    revoked BOOLEAN NOT NULL DEFAULT FALSE
);
CREATE INDEX IF NOT EXISTS universe_invitations_by_universe ON universe_invitations(universe_id, id DESC);

ALTER TABLE universe_changes DROP CONSTRAINT IF EXISTS universe_changes_action_check;
ALTER TABLE universe_changes ADD CONSTRAINT universe_changes_action_check CHECK (action IN (
    'created', 'seed', 'speed', 'registration', 'announcement', 'state', 'merged',
    'merge_announced', 'merge_started', 'merge_cancelled',
    'access', 'invitation_issued', 'invitation_revoked'
));

-- Invitations are scoped to their issuing universe, never to a merge target.
CREATE OR REPLACE FUNCTION universe_member_tables()
RETURNS SETOF REGCLASS
LANGUAGE SQL
STABLE
AS $$
    SELECT class.oid::REGCLASS
    FROM pg_class AS class
    JOIN pg_attribute AS field ON field.attrelid = class.oid
    WHERE class.relnamespace = 'public'::REGNAMESPACE
      AND class.relkind IN ('r', 'p')
      AND NOT class.relispartition
      AND field.attname = 'universe_id'
      AND field.atttypid = 'BIGINT'::REGTYPE
      AND NOT field.attisdropped
      AND class.relname NOT IN (
          'universe_invitations', 'universe_changes', 'communication_channel_policies',
          'gameplay_modifiers', 'production_rate_changes',
          'directory_universes', 'directory_accounts', 'directory_email_claims',
          'chat_channels', 'live_events'
      )
    ORDER BY class.relname
$$;
