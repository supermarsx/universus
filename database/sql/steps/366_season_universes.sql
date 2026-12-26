-- A competition is only a seasonal universe when staff explicitly publish it.
ALTER TABLE universes ADD COLUMN IF NOT EXISTS season_id INTEGER REFERENCES ladders(id),
    ADD COLUMN IF NOT EXISTS season_price INTEGER NOT NULL DEFAULT 0 CHECK (season_price BETWEEN 0 AND 50000);
CREATE UNIQUE INDEX IF NOT EXISTS one_season_world ON universes(season_id) WHERE season_id IS NOT NULL;
CREATE TABLE IF NOT EXISTS season_passes (
    ladder_id INTEGER NOT NULL REFERENCES ladders(id),
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    price INTEGER NOT NULL CHECK (price BETWEEN 1 AND 50000),
    acquired_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (ladder_id,user_id)
);
CREATE INDEX IF NOT EXISTS season_pass_owner ON season_passes(user_id);

CREATE OR REPLACE FUNCTION season_details(world BIGINT)
RETURNS JSONB LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT jsonb_build_object('id',l.id,'name',l.name,'price',u.season_price,
      'category',l.category,'basis',l.basis,'description',l.description,'rewards',l.rewards,
      'startsAtUnix',extract(epoch FROM l.start_time)::bigint,
      'endsAtUnix',extract(epoch FROM l.end_time)::bigint,
      'ended',l.end_time <= now() AT TIME ZONE 'UTC' OR l.closed_at IS NOT NULL OR l.cancelled_at IS NOT NULL)
    FROM universes u JOIN ladders l ON l.id=u.season_id WHERE u.id=world
$$;

CREATE OR REPLACE FUNCTION season_access(world BIGINT, person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT CASE WHEN u.season_id IS NULL THEN 'open'
      WHEN l.cancelled_at IS NOT NULL OR l.closed_at IS NOT NULL OR l.end_time <= now() AT TIME ZONE 'UTC' THEN 'ended'
      WHEN l.start_time > now() AT TIME ZONE 'UTC' THEN 'pending'
      WHEN u.season_price > 0 AND NOT EXISTS (SELECT FROM season_passes WHERE ladder_id=l.id AND user_id=person) THEN 'pass'
      ELSE 'open' END
    FROM universes u LEFT JOIN ladders l ON l.id=u.season_id WHERE u.id=world
$$;

ALTER TABLE universe_changes DROP CONSTRAINT IF EXISTS universe_changes_action_check;
ALTER TABLE universe_changes ADD CONSTRAINT universe_changes_action_check CHECK (action IN (
    'created', 'seed', 'speed', 'registration', 'announcement', 'state', 'merged',
    'merge_announced', 'merge_started', 'merge_cancelled',
    'access', 'invitation_issued', 'invitation_revoked', 'renamed', 'season'
));
