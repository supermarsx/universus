-- What several shards and several copies of a service need from each database
-- (SHD-009, SHD-012 to SHD-014): leases with a rising number, ids that no other
-- shard gives out, and people whose account is on another shard.

-- ---------------------------------------------------------------------------
-- Work that only one process may do at a time
-- ---------------------------------------------------------------------------

-- The fence rises whenever the lease changes hands. A former holder still has
-- its old number, and every write that names it is refused.
CREATE TABLE IF NOT EXISTS service_leases (
    name TEXT PRIMARY KEY CHECK (char_length(name) BETWEEN 1 AND 200),
    holder TEXT NOT NULL,
    fence BIGINT NOT NULL DEFAULT 1 CHECK (fence > 0),
    acquired_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

-- The fence of the lease, or NULL while somebody else holds it. The holder
-- itself gets its number again and more time.
CREATE OR REPLACE FUNCTION lease_acquire(p_name TEXT, p_holder TEXT, p_seconds INTEGER)
RETURNS BIGINT
LANGUAGE SQL
AS $$
    INSERT INTO service_leases AS lease (name, holder, expires_at)
    VALUES (p_name, p_holder, clock_timestamp() + make_interval(secs => p_seconds))
    ON CONFLICT (name) DO UPDATE
    SET fence = lease.fence
            + CASE WHEN lease.holder = EXCLUDED.holder
                        AND lease.expires_at > clock_timestamp() THEN 0 ELSE 1 END,
        acquired_at = CASE WHEN lease.holder = EXCLUDED.holder
                                AND lease.expires_at > clock_timestamp()
                           THEN lease.acquired_at ELSE clock_timestamp() END,
        holder = EXCLUDED.holder,
        expires_at = EXCLUDED.expires_at
    WHERE lease.holder = EXCLUDED.holder OR lease.expires_at <= clock_timestamp()
    RETURNING fence
$$;

-- FALSE if the lease has passed to somebody else.
CREATE OR REPLACE FUNCTION lease_renew(p_name TEXT, p_fence BIGINT, p_seconds INTEGER)
RETURNS BOOLEAN
LANGUAGE SQL
AS $$
    WITH renewed AS (
        UPDATE service_leases
        SET expires_at = clock_timestamp() + make_interval(secs => p_seconds)
        WHERE name = p_name AND fence = p_fence
        RETURNING 1
    )
    SELECT EXISTS (SELECT 1 FROM renewed)
$$;

CREATE OR REPLACE FUNCTION lease_release(p_name TEXT, p_fence BIGINT)
RETURNS VOID
LANGUAGE SQL
AS $$
    UPDATE service_leases SET expires_at = clock_timestamp()
    WHERE name = p_name AND fence = p_fence
$$;

-- For the transaction that writes: it fails if the lease has a new holder, and
-- nobody becomes the new holder before it ends.
CREATE OR REPLACE FUNCTION lease_require(p_name TEXT, p_fence BIGINT)
RETURNS VOID
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM 1 FROM service_leases WHERE name = p_name AND fence = p_fence FOR SHARE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'the lease % is no longer held with number %', p_name, p_fence
            USING ERRCODE = 'UV010';
    END IF;
END $$;

-- Every claim of a task counts. Only the latest one may record its end.
ALTER TABLE scheduled_tasks ADD COLUMN IF NOT EXISTS fence BIGINT NOT NULL DEFAULT 0;

-- Which copies of a service work on this shard.
CREATE TABLE IF NOT EXISTS worker_heartbeats (
    service TEXT NOT NULL,
    instance TEXT NOT NULL,
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (service, instance)
);

-- ---------------------------------------------------------------------------
-- Numbers of rows
-- ---------------------------------------------------------------------------

-- With several shards each takes its numbers from blocks that the directory
-- gives out once, so a universe can move without new numbers for its rows.
-- With one shard nothing of this is used.
CREATE TABLE IF NOT EXISTS directory_id_blocks (
    table_name TEXT NOT NULL,
    block INTEGER NOT NULL CHECK (block >= 0),
    shard_id TEXT NOT NULL REFERENCES directory_shards (shard_id) ON DELETE RESTRICT,
    taken_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (table_name, block)
);

-- The counters of all tables. "last" is the highest number in use.
CREATE OR REPLACE FUNCTION shard_id_counters()
RETURNS TABLE (table_name TEXT, wide BOOLEAN, last BIGINT, upper BIGINT)
LANGUAGE SQL
STABLE
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
    SELECT class.relname::TEXT, field.atttypid = 'BIGINT'::REGTYPE,
           COALESCE(pg_sequence_last_value(counter.oid), 0), settings.seqmax
    FROM pg_class AS counter
    JOIN pg_sequence AS settings ON settings.seqrelid = counter.oid
    JOIN pg_depend AS owned ON owned.objid = counter.oid
         AND owned.classid = 'pg_class'::REGCLASS AND owned.refclassid = 'pg_class'::REGCLASS
         AND owned.deptype IN ('a', 'i') AND owned.refobjsubid > 0
    JOIN pg_class AS class ON class.oid = owned.refobjid
    JOIN pg_attribute AS field ON field.attrelid = class.oid AND field.attnum = owned.refobjsubid
    WHERE counter.relnamespace = 'public'::REGNAMESPACE
      AND field.attname = 'id'
      AND field.atttypid IN ('INTEGER'::REGTYPE, 'BIGINT'::REGTYPE)
      AND class.relname <> 'universes'
      AND class.relname NOT LIKE 'directory\_%'
      AND class.relname NOT LIKE 'universus\_%'
    ORDER BY 1
$$;

-- Continue a counter in the block p_first to p_last. It never goes back.
CREATE OR REPLACE FUNCTION shard_use_id_block(p_table TEXT, p_first BIGINT, p_last BIGINT)
RETURNS VOID
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
    counter TEXT := pg_get_serial_sequence(format('public.%I', p_table), 'id');
    current_value BIGINT;
BEGIN
    IF counter IS NULL OR NOT EXISTS (
        SELECT 1 FROM shard_id_counters() AS known WHERE known.table_name = p_table
    ) OR p_first < 1 OR p_last <= p_first THEN
        RAISE EXCEPTION 'no block % to % for %', p_first, p_last, p_table;
    END IF;
    current_value := COALESCE(pg_sequence_last_value(counter::REGCLASS), 0);
    IF current_value >= p_last THEN
        RAISE EXCEPTION '% is already past %', p_table, p_last;
    END IF;
    IF current_value < p_first THEN
        EXECUTE format('ALTER SEQUENCE %s MAXVALUE %s RESTART WITH %s', counter, p_last, p_first);
    ELSE
        EXECUTE format('ALTER SEQUENCE %s MAXVALUE %s', counter, p_last);
    END IF;
END $$;

-- The chat channels that a new database comes with have the same numbers
-- everywhere. While nobody has used them they can take new ones. Their names
-- follow the universe, whose number has changed as well: another universe of
-- the old number may move here.
CREATE OR REPLACE FUNCTION shard_renumber_unused_channels(p_first BIGINT)
RETURNS VOID
LANGUAGE SQL
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
    UPDATE chat_channels SET channel_name = format('universe %s %s', universe_id, channel_type)
    WHERE universe_id IS NOT NULL
      AND channel_name <> format('universe %s %s', universe_id, channel_type);
    UPDATE chat_channels AS channel SET id = nextval(pg_get_serial_sequence('chat_channels', 'id'))
    WHERE channel.universe_id IS NOT NULL AND channel.id < p_first
      AND NOT EXISTS (SELECT 1 FROM users WHERE users.universe_id = channel.universe_id)
      AND NOT EXISTS (SELECT 1 FROM chat_messages WHERE chat_messages.channel_id = channel.id)
$$;

-- ---------------------------------------------------------------------------
-- People whose account is on another shard
-- ---------------------------------------------------------------------------

-- Staff act on every shard, and what they did refers to their account. Where
-- the account itself is on another shard, an entry without any private data
-- stands for it. It belongs to universe 0, which nobody can play in.
CREATE OR REPLACE FUNCTION person_elsewhere(p_user_id INTEGER, p_username TEXT)
RETURNS VOID
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    here BIGINT;
BEGIN
    SELECT universe_id INTO here FROM users WHERE id = p_user_id;
    IF here = 0 THEN
        RETURN;
    ELSIF here IS NOT NULL THEN
        RAISE EXCEPTION 'account % of another shard has the number of an account here', p_user_id
            USING ERRCODE = 'UV011';
    END IF;
    INSERT INTO universes (id, name, speed, registration_open, seed, state, closed_at)
    VALUES (0, 'elsewhere', 1, FALSE, 0, 'closed', now())
    ON CONFLICT DO NOTHING;
    DELETE FROM chat_channels WHERE universe_id = 0;
    INSERT INTO users (id, universe_id, username, email, password_hash, is_banned)
    VALUES (p_user_id, 0,
            CASE WHEN EXISTS (SELECT 1 FROM users WHERE lower(username) = lower(p_username))
                 THEN 'account ' || p_user_id ELSE p_username END,
            'account-' || p_user_id || '@elsewhere.invalid', '!', TRUE);
    DELETE FROM directory_sync_queue WHERE user_id = p_user_id;
END $$;

-- A member of staff whose account and rights are on another shard. The service
-- has checked them there, holds them there for as long as this transaction
-- lasts, and names them here:
--   {"userId": 7, "grants": [{"universeId": null, "permissions": ["*"]}]}
CREATE OR REPLACE FUNCTION staff_permissions(p_user_id INTEGER, p_universe_id BIGINT)
RETURNS TEXT[]
LANGUAGE SQL
STABLE
AS $$
    WITH visitor AS (
        SELECT NULLIF(current_setting('app.visiting_staff', TRUE), '')::JSONB AS staff
    )
    SELECT COALESCE(array_agg(DISTINCT name ORDER BY name), ARRAY[]::TEXT[])
    FROM (
        SELECT permissions.name::TEXT AS name
        FROM staff_role_grants AS held
        JOIN users ON users.id = held.user_id
        JOIN role_permissions ON role_permissions.role_id = held.role_id
        JOIN permissions ON permissions.id = role_permissions.permission_id
        WHERE held.user_id = p_user_id
          AND (held.universe_id IS NULL OR held.universe_id = p_universe_id)
          AND (held.expires_at IS NULL OR held.expires_at > now())
          AND NOT users.is_banned
          AND NOT users.privacy_restriction_active
          AND NOT users.privacy_erasure_pending
          AND users.privacy_erased_at IS NULL
        UNION ALL
        SELECT jsonb_array_elements_text(held.value->'permissions')
        FROM visitor, jsonb_array_elements(visitor.staff->'grants') AS held
        WHERE (visitor.staff->>'userId')::INTEGER = p_user_id
          AND (held.value->>'universeId' IS NULL
               OR (held.value->>'universeId')::BIGINT = p_universe_id)
    ) AS all_held
$$;
