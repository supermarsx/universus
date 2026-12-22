-- What a shard knows about itself, and the accounts whose directory entry must
-- be brought up to date.

CREATE TABLE shard_registration (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    -- Refuses a service whose settings name this database as another shard.
    shard_id TEXT NOT NULL,
    directory_id UUID NOT NULL,
    -- Whether that directory is this database.
    embedded BOOLEAN NOT NULL,
    registered_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE SEQUENCE directory_sync_version_seq;

-- One row per account that changed. No foreign key: the row outlives a deleted
-- account, so that its name is released.
CREATE TABLE directory_sync_queue (
    user_id INTEGER PRIMARY KEY,
    version BIGINT NOT NULL DEFAULT nextval('directory_sync_version_seq'),
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error TEXT
);
ALTER SEQUENCE directory_sync_version_seq OWNED BY directory_sync_queue.version;
CREATE INDEX idx_directory_sync_queue_due ON directory_sync_queue (next_attempt_at, user_id);

CREATE FUNCTION queue_directory_sync() RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    changed_user INTEGER;
BEGIN
    IF TG_OP = 'DELETE' THEN
        changed_user := OLD.id;
    ELSIF TG_OP = 'UPDATE'
          AND NEW.username IS NOT DISTINCT FROM OLD.username
          AND NEW.email IS NOT DISTINCT FROM OLD.email
          AND NEW.universe_id IS NOT DISTINCT FROM OLD.universe_id THEN
        RETURN NULL;
    ELSE
        changed_user := NEW.id;
    END IF;
    INSERT INTO directory_sync_queue (user_id) VALUES (changed_user)
    ON CONFLICT (user_id) DO UPDATE
    SET version = nextval('directory_sync_version_seq'),
        attempts = 0, next_attempt_at = now(), last_error = NULL;
    RETURN NULL;
END
$$;

CREATE TRIGGER trg_users_directory_sync
AFTER INSERT OR DELETE OR UPDATE OF username, email, universe_id ON users
FOR EACH ROW EXECUTE FUNCTION queue_directory_sync();

INSERT INTO directory_sync_queue (user_id)
SELECT id FROM users
ON CONFLICT (user_id) DO NOTHING;

-- Moves the next universe id up into the range of this shard. The services may
-- use the sequence but not set it, so the function runs with its owner's rights;
-- it can only move the sequence forward.
CREATE FUNCTION raise_universe_ids(range_start BIGINT) RETURNS VOID
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    sequence_name TEXT := pg_get_serial_sequence('public.universes', 'id');
    highest BIGINT;
    current_value BIGINT;
BEGIN
    IF range_start < 1000000 OR range_start > 2000000000 OR range_start % 1000000 <> 0 THEN
        RAISE EXCEPTION 'invalid universe id range: %', range_start;
    END IF;
    LOCK TABLE public.universes IN SHARE ROW EXCLUSIVE MODE;
    SELECT GREATEST(range_start, COALESCE(MAX(id), 0)) INTO highest
    FROM public.universes WHERE id >= range_start AND id < range_start + 1000000;
    EXECUTE format('SELECT last_value FROM %s', sequence_name) INTO current_value;
    IF current_value < highest THEN
        PERFORM setval(sequence_name, highest, TRUE);
    END IF;
END
$$;
