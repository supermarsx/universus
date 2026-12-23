-- What still took one database for granted (SHD-009, SHD-015, SHD-016).

-- ---------------------------------------------------------------------------
-- An alliance belongs to a universe
-- ---------------------------------------------------------------------------

-- It was found through its founder only, and its name and tag were taken on the
-- whole database. So two universes that never met could not come to one shard.
-- Now both are unique within a universe.
ALTER TABLE alliances ADD COLUMN IF NOT EXISTS universe_id BIGINT;
UPDATE alliances SET universe_id = founder.universe_id
FROM users AS founder
WHERE founder.id = alliances.founder_id AND alliances.universe_id IS DISTINCT FROM founder.universe_id;

CREATE OR REPLACE FUNCTION alliance_takes_universe()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.universe_id IS NULL THEN
        SELECT universe_id INTO NEW.universe_id FROM users WHERE id = NEW.founder_id;
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS alliances_take_universe ON alliances;
CREATE TRIGGER alliances_take_universe
BEFORE INSERT ON alliances
FOR EACH ROW EXECUTE FUNCTION alliance_takes_universe();

ALTER TABLE alliances ALTER COLUMN universe_id SET NOT NULL;
ALTER TABLE alliances
    DROP CONSTRAINT IF EXISTS alliances_universe_founder_fkey,
    ADD CONSTRAINT alliances_universe_founder_fkey FOREIGN KEY (universe_id, founder_id)
        REFERENCES users(universe_id, id) ON DELETE CASCADE DEFERRABLE;

DROP INDEX IF EXISTS alliances_live_name;
DROP INDEX IF EXISTS alliances_live_tag;
CREATE UNIQUE INDEX alliances_live_name
    ON alliances (universe_id, lower(name)) WHERE disbanded_at IS NULL;
CREATE UNIQUE INDEX alliances_live_tag
    ON alliances (universe_id, lower(tag)) WHERE disbanded_at IS NULL;

-- ---------------------------------------------------------------------------
-- What a move takes along
-- ---------------------------------------------------------------------------

-- The channel of an alliance has no universe of its own. It stayed behind, and
-- the move ended when its lines were to leave without it.
INSERT INTO universe_move_exceptions (table_name, kind, condition) VALUES
    ('chat_channels', 'universe',
     'universe_id = ANY ($1)
      OR alliance_id IN (SELECT id FROM public.alliances WHERE universe_id = ANY ($1))')
ON CONFLICT (table_name) DO UPDATE SET kind = EXCLUDED.kind, condition = EXCLUDED.condition;

-- The copy on the way has to work out what a table works out. Without that the
-- pseudonym of usage statistics was missing, and no universe could move as soon
-- as one of its players allowed them.
CREATE OR REPLACE FUNCTION shard_copy_table(p_schema TEXT, p_table TEXT)
RETURNS VOID
LANGUAGE plpgsql
SET search_path = pg_catalog, public
AS $$
DECLARE
    copied TEXT := format('%I.%I', p_schema, p_table);
    key TEXT;
BEGIN
    IF p_schema !~ '^arriving_[0-9]+$' THEN
        RAISE EXCEPTION '% is no place for a copy', p_schema USING ERRCODE = '22023';
    END IF;
    IF to_regclass(copied) IS NOT NULL THEN
        RETURN;
    END IF;
    SELECT string_agg(quote_ident(attname), ', ' ORDER BY attname) INTO key
    FROM pg_index JOIN pg_attribute ON attrelid = indrelid AND attnum = ANY (indkey)
    WHERE indrelid = format('public.%I', p_table)::REGCLASS AND indisprimary;
    EXECUTE format('CREATE TABLE %s (LIKE public.%I INCLUDING GENERATED, PRIMARY KEY (%s))',
                   copied, p_table, key);
END;
$$;

-- The entry for a person whose account is elsewhere. A bot keeps its mark: the
-- name alone was refused.
CREATE OR REPLACE FUNCTION person_elsewhere(p_user_id INTEGER, p_username TEXT)
RETURNS VOID
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    here BIGINT;
    shown TEXT;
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
    shown := CASE WHEN EXISTS (SELECT 1 FROM users WHERE lower(username) = lower(p_username))
                  THEN 'account ' || p_user_id ELSE p_username END;
    INSERT INTO users (id, universe_id, username, email, password_hash, is_banned, is_bot)
    VALUES (p_user_id, 0, shown, 'account-' || p_user_id || '@elsewhere.invalid', '!', TRUE,
            right(shown, 6) = ' [BOT]');
    DELETE FROM directory_sync_queue WHERE user_id = p_user_id;
END $$;

-- ---------------------------------------------------------------------------
-- Rights of staff
-- ---------------------------------------------------------------------------

-- A right belongs to the person and is kept with the account. Its universe may be
-- on any shard, so this database cannot know whether it exists; the directory
-- does. Nothing deletes a universe: it is closed.
ALTER TABLE staff_role_grants DROP CONSTRAINT IF EXISTS staff_role_grants_universe_id_fkey;

-- A right for a universe that was merged into another one here counts there, also
-- if the right is kept on another shard, which a merge does not reach.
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
               OR (held.value->>'universeId')::BIGINT = p_universe_id
               OR (held.value->>'universeId')::BIGINT = ANY (universe_with_merged(p_universe_id)))
    ) AS all_held
$$;

-- The game needs a superadmin, not every database. A visitor who is one, without
-- an end or a limit, may take the role from the last one here.
CREATE OR REPLACE FUNCTION staff_require_a_superadmin()
RETURNS VOID
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(7614882138);
    IF NOT EXISTS (
        SELECT 1
        FROM staff_role_grants AS held
        JOIN roles ON roles.id = held.role_id AND roles.name = 'superadmin'
        JOIN users ON users.id = held.user_id
        WHERE NOT users.is_banned
          AND NOT users.privacy_restriction_active
          AND NOT users.privacy_erasure_pending
          AND users.privacy_erased_at IS NULL
    ) AND NOT EXISTS (
        SELECT 1
        FROM jsonb_array_elements(
            NULLIF(current_setting('app.visiting_staff', TRUE), '')::JSONB->'rights') AS held
        WHERE held.value->'permissions' ? '*'
          AND held.value->>'universeId' IS NULL AND held.value->>'expiresAtUnix' IS NULL
    ) THEN
        RAISE EXCEPTION 'the last superadmin cannot be removed, banned, restricted or erased'
            USING ERRCODE = 'UV001';
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- Privacy requests are handled by staff from anywhere
-- ---------------------------------------------------------------------------

-- Whoever handles a request needs the right for its universe, not an account in
-- it. That person may have the account on another shard and is then named by the
-- entry that stands for it here.
DO $$
DECLARE
    item RECORD;
    old NAME;
BEGIN
    FOR item IN
        SELECT * FROM (VALUES
            ('gdpr_requests', 'legal_hold_by_admin_id'),
            ('gdpr_requests', 'legal_hold_released_by_admin_id'),
            ('privacy_request_events', 'actor_user_id'),
            ('privacy_admin_decisions', 'admin_user_id'),
            ('privacy_consent_events', 'changed_by_user_id'),
            ('privacy_communication_preference_events', 'changed_by_user_id'),
            ('privacy_execution_events', 'actor_user_id'),
            ('privacy_retention_runs', 'actor_user_id'),
            ('privacy_restriction_events', 'actor_user_id'),
            ('privacy_retention_settings', 'changed_by_admin_id')
        ) AS list (child, field)
    LOOP
        -- Whatever name it was given.
        FOR old IN
            SELECT conname FROM pg_constraint
            WHERE contype = 'f' AND conrelid = item.child::REGCLASS
              AND confrelid = 'users'::REGCLASS
              AND conkey @> ARRAY[(SELECT attnum FROM pg_attribute
                                   WHERE attrelid = item.child::REGCLASS
                                     AND attname = item.field)]
        LOOP
            EXECUTE format('ALTER TABLE %I DROP CONSTRAINT %I', item.child, old);
        END LOOP;
        EXECUTE format(
            'ALTER TABLE %I ADD CONSTRAINT %I FOREIGN KEY (%I) REFERENCES users(id)
             ON DELETE RESTRICT DEFERRABLE',
            item.child, left(item.child || '_' || item.field, 56) || '_staff', item.field
        );
    END LOOP;
END $$;

-- staff_handles_privacy() knows nobody who is banned, restricted or erased.
CREATE OR REPLACE FUNCTION privacy_validate_admin_decision()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    request_row gdpr_requests%ROWTYPE;
BEGIN
    SELECT * INTO request_row FROM gdpr_requests WHERE id = NEW.request_id;
    IF NOT FOUND
       OR request_row.universe_id <> NEW.universe_id
       OR request_row.user_id <> NEW.user_id THEN
        RAISE EXCEPTION 'privacy decision tenant/request mismatch'
            USING ERRCODE = '23514';
    END IF;
    IF NOT staff_handles_privacy(NEW.admin_user_id, NEW.universe_id) THEN
        RAISE EXCEPTION 'privacy decision requires an active tenant administrator'
            USING ERRCODE = '42501';
    END IF;
    IF NEW.admin_user_id = NEW.user_id THEN
        RAISE EXCEPTION 'administrator cannot decide their own privacy request'
            USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE FUNCTION privacy_validate_request_event_actor()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.actor_type = 'user' THEN
        IF NEW.actor_user_id IS NULL OR NEW.actor_user_id <> NEW.user_id THEN
            RAISE EXCEPTION 'privacy user event actor must be the request subject'
                USING ERRCODE = '42501';
        END IF;
    ELSIF NEW.actor_type = 'admin' THEN
        IF NEW.actor_user_id IS NULL
           OR NOT staff_handles_privacy(NEW.actor_user_id, NEW.universe_id) THEN
            RAISE EXCEPTION 'privacy event requires an active tenant administrator'
                USING ERRCODE = '42501';
        END IF;
    ELSIF NEW.actor_user_id IS NOT NULL THEN
        RAISE EXCEPTION 'privacy worker/system events cannot name a user actor'
            USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE FUNCTION privacy_validate_restriction_event_actor()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.actor_type = 'user' AND NEW.actor_user_id <> NEW.user_id THEN
        RAISE EXCEPTION 'a user may only change their own restriction'
            USING ERRCODE = '42501';
    ELSIF NEW.actor_type = 'admin' AND (
        NEW.actor_user_id IS NOT DISTINCT FROM NEW.user_id
        OR NOT staff_handles_privacy(NEW.actor_user_id, NEW.universe_id)
    ) THEN
        RAISE EXCEPTION 'restriction change requires another active tenant administrator'
            USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE FUNCTION privacy_prepare_consent_change()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    actor_kind TEXT;
    actor_id INTEGER;
BEGIN
    IF TG_OP = 'UPDATE' THEN
        IF NEW.universe_id <> OLD.universe_id OR NEW.user_id <> OLD.user_id
           OR NEW.purpose <> OLD.purpose OR NEW.channel <> OLD.channel THEN
            RAISE EXCEPTION 'consent identity is immutable' USING ERRCODE = '55000';
        END IF;
        NEW.version := OLD.version + 1;
        NEW.updated_at := now();
    END IF;
    actor_kind := COALESCE(NULLIF(current_setting('app.privacy_actor_type', TRUE), ''), 'system');
    IF actor_kind NOT IN ('user', 'admin', 'system') THEN actor_kind := 'system'; END IF;
    actor_id := NULLIF(current_setting('app.privacy_actor_user_id', TRUE), '')::INTEGER;
    IF actor_kind = 'user' AND actor_id IS DISTINCT FROM NEW.user_id THEN
        RAISE EXCEPTION 'a user may only change their own consent'
            USING ERRCODE = '42501';
    ELSIF actor_kind = 'admin'
          AND (actor_id IS NULL OR NOT staff_handles_privacy(actor_id, NEW.universe_id)) THEN
        RAISE EXCEPTION 'consent change requires an active tenant administrator'
            USING ERRCODE = '42501';
    ELSIF actor_kind = 'system' AND actor_id IS NOT NULL THEN
        RAISE EXCEPTION 'system consent changes cannot impersonate a user'
            USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE FUNCTION privacy_prepare_communication_change()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    actor_kind TEXT;
    actor_id INTEGER;
BEGIN
    IF TG_OP = 'UPDATE' THEN
        IF NEW.universe_id <> OLD.universe_id OR NEW.user_id <> OLD.user_id
           OR NEW.channel <> OLD.channel OR NEW.category <> OLD.category THEN
            RAISE EXCEPTION 'communication preference identity is immutable'
                USING ERRCODE = '55000';
        END IF;
        NEW.version := OLD.version + 1;
        NEW.updated_at := now();
    END IF;
    actor_kind := COALESCE(NULLIF(current_setting('app.privacy_actor_type', TRUE), ''), 'system');
    IF actor_kind NOT IN ('user', 'admin', 'system') THEN actor_kind := 'system'; END IF;
    actor_id := NULLIF(current_setting('app.privacy_actor_user_id', TRUE), '')::INTEGER;
    IF actor_kind = 'user' AND actor_id IS DISTINCT FROM NEW.user_id THEN
        RAISE EXCEPTION 'a user may only change their own communication preferences'
            USING ERRCODE = '42501';
    ELSIF actor_kind = 'admin'
          AND (actor_id IS NULL OR NOT staff_handles_privacy(actor_id, NEW.universe_id)) THEN
        RAISE EXCEPTION 'preference change requires an active tenant administrator'
            USING ERRCODE = '42501';
    ELSIF actor_kind = 'system' AND actor_id IS NOT NULL THEN
        RAISE EXCEPTION 'system preference changes cannot impersonate a user'
            USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;

-- The two tables of retention followed at the switch of a merge because of the
-- key to the account that is gone above. The settings must do so still: they
-- are put right there.
CREATE OR REPLACE FUNCTION universe_switch_tables()
RETURNS SETOF REGCLASS
LANGUAGE SQL
STABLE
AS $$
    WITH member AS (
        SELECT name, attnum AS universe
        FROM universe_member_tables() AS name
        JOIN pg_attribute ON attrelid = name AND attname = 'universe_id'
    ), key AS (
        SELECT key.conrelid, key.confrelid
        FROM pg_constraint AS key
        JOIN member ON member.name = key.conrelid AND member.universe = ANY (key.conkey)
        WHERE key.contype = 'f' AND key.confrelid IN (SELECT name FROM member)
    )
    SELECT name FROM member
    WHERE name IN (SELECT conrelid FROM key UNION SELECT confrelid FROM key)
       OR name IN ('debris_fields'::REGCLASS, 'privacy_retention_runs'::REGCLASS,
                   'privacy_retention_settings'::REGCLASS)
       OR EXISTS (
           SELECT 1 FROM pg_index AS uniq
           WHERE uniq.indrelid = member.name AND uniq.indisunique
             AND member.universe = ANY (uniq.indkey::SMALLINT[])
             -- With the identity of the row, or of another one that belongs to
             -- one universe, two rows cannot be equal.
             AND NOT EXISTS (
                 SELECT 1 FROM pg_constraint AS known
                 WHERE known.conrelid = member.name
                   AND ((known.contype = 'p' AND NOT member.universe = ANY (known.conkey))
                        OR (known.contype = 'f' AND known.confrelid <> 'universes'::REGCLASS))
                   AND known.conkey <@ uniq.indkey::SMALLINT[]
             )
       )
    ORDER BY name::TEXT
$$;

-- Staff may look at the game of a player on another shard. The session and the
-- rights of the person are then checked on this shard. NULL: they are here.
ALTER TABLE staff_views ADD COLUMN IF NOT EXISTS staff_home_shard_id TEXT;

-- The record of a merge that was called off names two universes that both live
-- on. These keys kept either of them from ever moving to another database. The
-- record stays where it was made. Nothing but a move deletes a universe, and no
-- move begins while a merge is open.
ALTER TABLE universe_merges
    DROP CONSTRAINT IF EXISTS universe_merges_source_id_fkey,
    DROP CONSTRAINT IF EXISTS universe_merges_target_id_fkey;
