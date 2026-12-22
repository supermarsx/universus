-- A merge of universes in small steps, beside normal play on the shard.
--
-- Step 128 altered tables while the merge ran, which needs every table for
-- itself. Now the schema allows a move at any time, but only as part of a merge
-- that is recorded in universe_merges:
--
--   settling   production so far is credited, some planets at a time
--   switching  players, places and all that refers to them by universe change
--              over in one short transaction, which locks only their rows
--   moving     history follows, some rows at a time
--   telling    owners of moved planets and renamed alliances get their notice
--   done
--
-- Until the switch a merge can be cancelled and nothing has changed. After it,
-- each step goes on where the last one ended. Both universes stay in
-- maintenance until the end.

-- ---------------------------------------------------------------------------
-- State of a merge
-- ---------------------------------------------------------------------------

ALTER TABLE universe_merges
    ADD COLUMN IF NOT EXISTS phase TEXT NOT NULL DEFAULT 'settling',
    ADD COLUMN IF NOT EXISTS requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ADD COLUMN IF NOT EXISTS updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ADD COLUMN IF NOT EXISTS switched_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS cancelled_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS cancel_reason TEXT,
    ADD COLUMN IF NOT EXISTS last_error TEXT,
    ADD COLUMN IF NOT EXISTS failures INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS source_speed INTEGER,
    ADD COLUMN IF NOT EXISTS target_speed INTEGER,
    ADD COLUMN IF NOT EXISTS settled_through INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS planets_total BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS planets_settled BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS rows_total BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS rows_moved BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS notices JSONB NOT NULL DEFAULT '[]',
    ADD COLUMN IF NOT EXISTS notices_sent INTEGER NOT NULL DEFAULT 0;

UPDATE universe_merges SET phase = 'done' WHERE completed_at IS NOT NULL;

ALTER TABLE universe_merges DROP CONSTRAINT IF EXISTS universe_merges_phase_valid;
ALTER TABLE universe_merges ADD CONSTRAINT universe_merges_phase_valid CHECK (
    phase IN ('settling', 'switching', 'moving', 'telling', 'done', 'cancelled')
    AND (phase = 'done') = (completed_at IS NOT NULL)
    AND (phase = 'cancelled') = (cancelled_at IS NOT NULL)
);

-- One at a time on a shard.
CREATE UNIQUE INDEX IF NOT EXISTS universe_merges_one_open
    ON universe_merges ((TRUE)) WHERE completed_at IS NULL AND cancelled_at IS NULL;

-- The merge that brought a planet here. Until its next reading, the time before
-- the switch counts at the rates of the universe it came from.
ALTER TABLE planets ADD COLUMN IF NOT EXISTS merge_id BIGINT;
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'planets'::regclass AND conname = 'planets_merge_id_fkey'
    ) THEN
        ALTER TABLE planets ADD CONSTRAINT planets_merge_id_fkey
            FOREIGN KEY (merge_id) REFERENCES universe_merges(id) ON DELETE SET NULL;
    END IF;
END $$;

-- Whether rows may pass from one universe to the other now.
CREATE OR REPLACE FUNCTION universe_merge_covers(p_from BIGINT, p_to BIGINT)
RETURNS BOOLEAN
LANGUAGE SQL
STABLE
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
    SELECT EXISTS (
        SELECT 1 FROM universe_merges
        WHERE completed_at IS NULL AND cancelled_at IS NULL
          AND phase IN ('switching', 'moving')
          AND source_id = p_from AND target_id = p_to
    )
$$;

-- Whether an update does nothing but take a row along in a merge.
CREATE OR REPLACE FUNCTION universe_merge_moves(p_old JSONB, p_new JSONB)
RETURNS BOOLEAN
LANGUAGE SQL
STABLE
AS $$
    SELECT p_old - 'universe_id' = p_new - 'universe_id'
       AND universe_merge_covers((p_old->>'universe_id')::BIGINT, (p_new->>'universe_id')::BIGINT)
$$;

-- ---------------------------------------------------------------------------
-- Triggers that must not see a move
-- ---------------------------------------------------------------------------

-- Many tables forbid changes, or record each one. A merge changes no fact. This
-- limits a trigger that fires on every update to those that are not such a
-- move; its other events go to a second trigger with the suffix _events.
--
-- A later step that gives a table with a universe_id such a trigger calls this
-- for it. A trigger for named columns (UPDATE OF ...) needs nothing.
CREATE OR REPLACE FUNCTION universe_merge_exempt_trigger(p_table REGCLASS, p_trigger NAME)
RETURNS VOID
LANGUAGE plpgsql
AS $$
DECLARE
    parts TEXT[];
    others TEXT;
    condition TEXT := 'OLD.universe_id IS NOT DISTINCT FROM NEW.universe_id'
        ' OR NOT universe_merge_moves(to_jsonb(OLD), to_jsonb(NEW))';
BEGIN
    SELECT regexp_match(
        pg_get_triggerdef(oid),
        '^CREATE TRIGGER \S+ (BEFORE|AFTER) (.*?) ON \S+ FOR EACH ROW (?:WHEN \((.*)\) )?(EXECUTE FUNCTION .*)$'
    ) INTO parts
    FROM pg_trigger WHERE tgrelid = p_table AND tgname = p_trigger;
    IF parts IS NULL OR parts[2] !~ '\mUPDATE\M' OR parts[2] ~ '\mUPDATE OF\M' THEN
        RAISE EXCEPTION 'trigger % of % does not fire on every update of a row', p_trigger, p_table;
    END IF;
    IF position('universe_merge_moves' IN COALESCE(parts[3], '')) > 0 THEN
        RETURN;
    END IF;
    SELECT string_agg(event, ' OR ') INTO others
    FROM unnest(string_to_array(parts[2], ' OR ')) AS event WHERE event <> 'UPDATE';
    EXECUTE format('DROP TRIGGER %I ON %s', p_trigger, p_table);
    EXECUTE format(
        'CREATE TRIGGER %I %s UPDATE ON %s FOR EACH ROW WHEN (%s) %s',
        p_trigger, parts[1], p_table,
        CASE WHEN parts[3] IS NULL THEN condition
             ELSE format('(%s) AND (%s)', parts[3], condition) END,
        parts[4]
    );
    IF others IS NOT NULL THEN
        EXECUTE format(
            'CREATE TRIGGER %I %s %s ON %s FOR EACH ROW %s%s',
            p_trigger || '_events', parts[1], others, p_table,
            CASE WHEN parts[3] IS NULL THEN '' ELSE format('WHEN (%s) ', parts[3]) END,
            parts[4]
        );
    END IF;
END $$;

DO $$
DECLARE
    found RECORD;
BEGIN
    FOR found IN
        SELECT tgrelid::REGCLASS AS member, tgname
        FROM pg_trigger
        WHERE tgrelid IN (SELECT universe_member_tables())
          AND NOT tgisinternal
          AND tgtype & 1 = 1    -- for each row
          AND tgtype & 16 = 16  -- on update
          AND tgattr::TEXT = '' -- of any column
        ORDER BY 1, 2
    LOOP
        PERFORM universe_merge_exempt_trigger(found.member, found.tgname);
    END LOOP;
END $$;

-- ---------------------------------------------------------------------------
-- History that follows after the switch
-- ---------------------------------------------------------------------------

-- These tables grow with time, not with the number of players. Their keys no
-- longer contain the universe; a trigger makes sure that it is the same one.

CREATE UNIQUE INDEX IF NOT EXISTS idx_planets_owner_identity ON planets (user_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_moons_planet_identity ON moons (planet_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_moons_owner_planet_identity ON moons (user_id, planet_id, id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_fleets_owner_identity ON fleets (user_id, id);
CREATE INDEX IF NOT EXISTS idx_combat_reports_fleet
    ON combat_reports (fleet_id) WHERE fleet_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_combat_reports_target_moon
    ON combat_reports (target_moon_id) WHERE target_moon_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_fleets_origin_moon
    ON fleets (origin_moon_id) WHERE origin_moon_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_fleets_target_moon
    ON fleets (target_moon_id) WHERE target_moon_id IS NOT NULL;

-- Both are kept by a key without the universe that exists already.
ALTER TABLE fleets
    DROP CONSTRAINT IF EXISTS fleets_universe_user_fkey,
    DROP CONSTRAINT IF EXISTS fleets_universe_acs_group_fkey,
    DROP CONSTRAINT IF EXISTS fleets_universe_origin_fkey,
    DROP CONSTRAINT IF EXISTS fleets_universe_origin_moon_fkey,
    DROP CONSTRAINT IF EXISTS fleets_universe_target_planet_fkey,
    DROP CONSTRAINT IF EXISTS fleets_universe_target_moon_fkey,
    ADD CONSTRAINT fleets_universe_origin_fkey FOREIGN KEY (user_id, origin_planet_id)
        REFERENCES planets(user_id, id) ON DELETE RESTRICT,
    ADD CONSTRAINT fleets_universe_origin_moon_fkey
        FOREIGN KEY (user_id, origin_planet_id, origin_moon_id)
        REFERENCES moons(user_id, planet_id, id) ON DELETE RESTRICT,
    ADD CONSTRAINT fleets_universe_target_planet_fkey FOREIGN KEY (target_planet_id)
        REFERENCES planets(id) ON DELETE RESTRICT,
    ADD CONSTRAINT fleets_universe_target_moon_fkey FOREIGN KEY (target_planet_id, target_moon_id)
        REFERENCES moons(planet_id, id) ON DELETE RESTRICT;

ALTER TABLE combat_reports
    DROP CONSTRAINT IF EXISTS combat_reports_universe_attacker_fkey,
    DROP CONSTRAINT IF EXISTS combat_reports_universe_defender_fkey,
    DROP CONSTRAINT IF EXISTS combat_reports_fleet_id_fkey,
    DROP CONSTRAINT IF EXISTS combat_reports_universe_target_planet_fkey,
    DROP CONSTRAINT IF EXISTS combat_reports_universe_target_moon_fkey,
    ADD CONSTRAINT combat_reports_fleet_id_fkey FOREIGN KEY (fleet_id)
        REFERENCES fleets(id) ON DELETE SET NULL,
    ADD CONSTRAINT combat_reports_universe_target_planet_fkey FOREIGN KEY (target_planet_id)
        REFERENCES planets(id) ON DELETE RESTRICT,
    ADD CONSTRAINT combat_reports_universe_target_moon_fkey
        FOREIGN KEY (target_planet_id, target_moon_id)
        REFERENCES moons(planet_id, id) ON DELETE RESTRICT;

ALTER TABLE espionage_reports
    DROP CONSTRAINT IF EXISTS espionage_reports_fleet_fkey,
    DROP CONSTRAINT IF EXISTS espionage_reports_spy_fkey,
    DROP CONSTRAINT IF EXISTS espionage_reports_target_owner_fkey,
    ADD CONSTRAINT espionage_reports_fleet_fkey FOREIGN KEY (fleet_id)
        REFERENCES fleets(id) ON DELETE SET NULL,
    ADD CONSTRAINT espionage_reports_spy_fkey FOREIGN KEY (spy_id)
        REFERENCES users(id) ON DELETE CASCADE,
    ADD CONSTRAINT espionage_reports_target_owner_fkey FOREIGN KEY (target_owner_id)
        REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE fleet_mission_events
    DROP CONSTRAINT IF EXISTS fleet_mission_events_universe_fleet_fkey,
    DROP CONSTRAINT IF EXISTS fleet_mission_events_universe_actor_fkey,
    ADD CONSTRAINT fleet_mission_events_universe_actor_fkey FOREIGN KEY (actor_user_id)
        REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE acs_group_members
    DROP CONSTRAINT IF EXISTS acs_group_members_universe_group_fkey,
    DROP CONSTRAINT IF EXISTS acs_group_members_universe_user_fleet_fkey,
    ADD CONSTRAINT acs_group_members_universe_user_fleet_fkey FOREIGN KEY (user_id, fleet_id)
        REFERENCES fleets(user_id, id) ON DELETE SET NULL (fleet_id);

ALTER TABLE planet_abandonments
    DROP CONSTRAINT IF EXISTS planet_abandonments_owner_fkey,
    ADD CONSTRAINT planet_abandonments_owner_fkey FOREIGN KEY (user_id)
        REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE market_listings
    DROP CONSTRAINT IF EXISTS market_listings_seller_fkey,
    ADD CONSTRAINT market_listings_seller_fkey FOREIGN KEY (seller_id)
        REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE communication_outbox
    DROP CONSTRAINT IF EXISTS communication_outbox_user_fk,
    ADD CONSTRAINT communication_outbox_user_fk FOREIGN KEY (user_id)
        REFERENCES users(id) ON DELETE RESTRICT;

ALTER TABLE communication_outbox_events
    DROP CONSTRAINT IF EXISTS communication_outbox_event_tenant_fk,
    ADD CONSTRAINT communication_outbox_event_tenant_fk FOREIGN KEY (outbox_id)
        REFERENCES communication_outbox(id) ON DELETE CASCADE;

-- Arguments: pairs of a column and the table whose id it holds. A missing row
-- is the business of the foreign key.
CREATE OR REPLACE FUNCTION universe_check_references()
RETURNS TRIGGER
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    reference TEXT;
    theirs BIGINT;
BEGIN
    FOR pair IN 0 .. TG_NARGS - 1 BY 2 LOOP
        EXECUTE format('SELECT ($1).%I::TEXT', TG_ARGV[pair]) INTO reference USING NEW;
        CONTINUE WHEN reference IS NULL;
        -- The lock keeps the universe of that row until this transaction ends.
        EXECUTE format('SELECT universe_id FROM %I WHERE id = %L FOR KEY SHARE',
                       TG_ARGV[pair + 1], reference) INTO theirs;
        CONTINUE WHEN theirs IS NULL OR theirs = NEW.universe_id
            OR universe_merge_covers(theirs, NEW.universe_id)
            OR universe_merge_covers(NEW.universe_id, theirs);
        RAISE EXCEPTION '% of % belongs to another universe', TG_ARGV[pair], TG_TABLE_NAME
            USING ERRCODE = '23503', TABLE = TG_TABLE_NAME, COLUMN = TG_ARGV[pair];
    END LOOP;
    RETURN NULL;
END $$;

-- The other side: a row cannot leave its history behind. Arguments: pairs of a
-- table and its column that holds the id of this row.
CREATE OR REPLACE FUNCTION universe_check_referrers()
RETURNS TRIGGER
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    found BOOLEAN;
BEGIN
    IF universe_merge_covers(OLD.universe_id, NEW.universe_id) THEN
        RETURN NULL;
    END IF;
    FOR pair IN 0 .. TG_NARGS - 1 BY 2 LOOP
        EXECUTE format('SELECT EXISTS (SELECT 1 FROM %I WHERE %I = $1 AND universe_id <> $2)',
                       TG_ARGV[pair], TG_ARGV[pair + 1])
            INTO found USING NEW.id, NEW.universe_id;
        IF found THEN
            RAISE EXCEPTION '% % is referred to by % of its universe', TG_TABLE_NAME, NEW.id,
                TG_ARGV[pair]
                USING ERRCODE = '23503', TABLE = TG_ARGV[pair], COLUMN = TG_ARGV[pair + 1];
        END IF;
    END LOOP;
    RETURN NULL;
END $$;

DO $$
DECLARE
    item RECORD;
    referrers TEXT;
BEGIN
    CREATE TEMPORARY TABLE universe_reference (child TEXT, field TEXT, parent TEXT) ON COMMIT DROP;
    INSERT INTO universe_reference VALUES
        ('fleets', 'user_id', 'users'),
        ('fleets', 'origin_planet_id', 'planets'),
        ('fleets', 'origin_moon_id', 'moons'),
        ('fleets', 'target_planet_id', 'planets'),
        ('fleets', 'target_moon_id', 'moons'),
        ('fleets', 'acs_group_id', 'acs_groups'),
        ('combat_reports', 'attacker_id', 'users'),
        ('combat_reports', 'defender_id', 'users'),
        ('combat_reports', 'fleet_id', 'fleets'),
        ('combat_reports', 'target_planet_id', 'planets'),
        ('combat_reports', 'target_moon_id', 'moons'),
        ('espionage_reports', 'fleet_id', 'fleets'),
        ('espionage_reports', 'spy_id', 'users'),
        ('espionage_reports', 'target_owner_id', 'users'),
        ('fleet_mission_events', 'fleet_id', 'fleets'),
        ('fleet_mission_events', 'actor_user_id', 'users'),
        ('acs_group_members', 'group_id', 'acs_groups'),
        ('acs_group_members', 'user_id', 'users'),
        ('acs_group_members', 'fleet_id', 'fleets'),
        ('planet_abandonments', 'user_id', 'users'),
        ('market_listings', 'seller_id', 'users'),
        ('communication_outbox', 'user_id', 'users'),
        ('communication_outbox_events', 'outbox_id', 'communication_outbox');
    FOR item IN
        SELECT child, string_agg(format('%I', field), ', ' ORDER BY field) AS fields,
               string_agg(format('%L, %L', field, parent), ', ' ORDER BY field) AS arguments
        FROM universe_reference GROUP BY child
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS universe_references_agree ON %I', item.child);
        EXECUTE format('CREATE TRIGGER universe_references_agree
                            AFTER INSERT OR UPDATE OF universe_id, %s ON %I FOR EACH ROW
                            EXECUTE FUNCTION universe_check_references(%s)',
                       item.fields, item.child, item.arguments);
    END LOOP;
    FOR item IN
        SELECT parent, string_agg(format('%L, %L', child, field), ', ' ORDER BY child, field)
                   AS arguments
        FROM universe_reference GROUP BY parent
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS universe_referrers_agree ON %I', item.parent);
        EXECUTE format('CREATE TRIGGER universe_referrers_agree
                            AFTER UPDATE OF universe_id ON %I FOR EACH ROW
                            WHEN (OLD.universe_id IS DISTINCT FROM NEW.universe_id)
                            EXECUTE FUNCTION universe_check_referrers(%s)',
                       item.parent, item.arguments);
    END LOOP;
END $$;

-- ---------------------------------------------------------------------------
-- Everything else that refers to a row by its universe changes over together
-- ---------------------------------------------------------------------------

-- Checked at the end of the switch instead of after each statement. They are
-- immediate everywhere else. A later step that adds such a key declares it
-- DEFERRABLE INITIALLY IMMEDIATE.
DO $$
DECLARE
    found RECORD;
BEGIN
    FOR found IN
        SELECT key.conrelid::REGCLASS AS member, key.conname
        FROM pg_constraint AS key
        WHERE key.contype = 'f' AND NOT key.condeferrable AND key.conparentid = 0
          AND key.conrelid IN (SELECT universe_member_tables())
          AND key.confrelid IN (SELECT universe_member_tables())
          AND EXISTS (
              SELECT 1 FROM pg_attribute
              WHERE attrelid = key.conrelid AND attnum = ANY (key.conkey)
                AND attname = 'universe_id'
          )
        ORDER BY 1, 2
    LOOP
        EXECUTE format('ALTER TABLE %s ALTER CONSTRAINT %I DEFERRABLE INITIALLY IMMEDIATE',
                       found.member, found.conname);
    END LOOP;
END $$;

-- The tables of the switch: those with a key that contains the universe, on
-- either side; debris, which is combined; and any table in which a row of one
-- universe can be in the way of a row of the other. All others follow later.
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
       OR name = 'debris_fields'::REGCLASS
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

-- Take players, places and all that refers to them by universe over. For the
-- transaction that has set the phase of this merge to switching. It locks rows
-- of the two universes only. Needs the owner of the tables, because services
-- may not change evidence.
DROP FUNCTION IF EXISTS universe_move_rows(BIGINT);
CREATE OR REPLACE FUNCTION universe_merge_switch(p_merge_id BIGINT)
RETURNS JSONB
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    source BIGINT;
    target BIGINT;
    member REGCLASS;
    moved BIGINT;
    counts JSONB := '{}';
    retention_before INTEGER;
    retention_setter INTEGER;
BEGIN
    SELECT source_id, target_id INTO source, target
    FROM universe_merges
    WHERE id = p_merge_id AND phase = 'switching' AND moved_rows IS NULL
    FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'merge % is not at its switch', p_merge_id USING ERRCODE = '55000';
    END IF;
    PERFORM 1 FROM universes WHERE id IN (source, target) ORDER BY id FOR UPDATE;
    IF (SELECT COUNT(*) FROM universes
        WHERE id IN (source, target) AND state = 'maintenance') <> 2 THEN
        RAISE EXCEPTION 'both universes must be in maintenance' USING ERRCODE = '55000';
    END IF;
    IF EXISTS (
        SELECT 1 FROM fleets
        WHERE universe_id IN (source, target)
          AND status IN ('outbound', 'holding', 'returning')
    ) THEN
        RAISE EXCEPTION 'a universe has fleets in flight' USING ERRCODE = '55000';
    END IF;

    SET CONSTRAINTS ALL DEFERRED;
    -- The latest retention setting of a universe applies. Moved rows are only
    -- history and must not change the one of the target.
    retention_before := privacy_evidence_retention_months(target);

    -- Players last: the end of their sessions looks for these in the new universe.
    FOR member IN
        SELECT name FROM universe_switch_tables() AS name
        ORDER BY name = 'users'::REGCLASS, name::TEXT
    LOOP
        EXECUTE format(
            'UPDATE %s SET universe_id = $1%s WHERE universe_id = $2', member,
            CASE member
                -- Their tokens name the old universe. A new epoch ends them.
                WHEN 'users'::REGCLASS THEN ', auth_epoch = auth_epoch + 1'
                WHEN 'planets'::REGCLASS THEN format(', merge_id = %s', p_merge_id)
                ELSE ''
            END
        ) USING target, source;
        GET DIAGNOSTICS moved = ROW_COUNT;
        IF moved > 0 THEN
            counts := counts || jsonb_build_object(member::TEXT, moved);
        END IF;
    END LOOP;
    SET CONSTRAINTS ALL IMMEDIATE;

    IF privacy_evidence_retention_months(target) <> retention_before THEN
        SELECT changed_by_admin_id INTO retention_setter
        FROM privacy_retention_settings WHERE universe_id = target
        ORDER BY id DESC LIMIT 1;
        INSERT INTO privacy_retention_settings
            (universe_id, evidence_retention_months, changed_by_admin_id, reason_code)
        VALUES (target, retention_before, retention_setter, 'universe_merge');
    END IF;

    UPDATE universe_merges
    SET moved_rows = counts, switched_at = clock_timestamp(), updated_at = clock_timestamp(),
        rows_moved = (SELECT COALESCE(SUM(value::BIGINT), 0) FROM jsonb_each_text(counts))
    WHERE id = p_merge_id;
    RETURN counts;
END $$;

-- Let at most p_limit rows of history follow. Returns how many did; 0 when all
-- have.
CREATE OR REPLACE FUNCTION universe_merge_move_history(p_merge_id BIGINT, p_limit INTEGER)
RETURNS BIGINT
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    source BIGINT;
    target BIGINT;
    member REGCLASS;
    counts JSONB;
    moved BIGINT;
    total BIGINT := 0;
BEGIN
    SELECT source_id, target_id, moved_rows INTO source, target, counts
    FROM universe_merges WHERE id = p_merge_id AND phase = 'moving' FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'merge % moves no history now', p_merge_id USING ERRCODE = '55000';
    END IF;
    FOR member IN
        SELECT universe_member_tables() EXCEPT SELECT universe_switch_tables()
    LOOP
        EXECUTE format(
            'UPDATE %1$s SET universe_id = $1
             WHERE universe_id = $2
               AND ctid = ANY (ARRAY(SELECT ctid FROM %1$s WHERE universe_id = $2 LIMIT $3))',
            member
        ) USING target, source, p_limit - total;
        GET DIAGNOSTICS moved = ROW_COUNT;
        IF moved > 0 THEN
            total := total + moved;
            counts := jsonb_set(counts, ARRAY[member::TEXT],
                to_jsonb(COALESCE((counts->>member::TEXT)::BIGINT, 0) + moved));
        END IF;
        EXIT WHEN total >= p_limit;
    END LOOP;
    UPDATE universe_merges
    SET moved_rows = counts, rows_moved = rows_moved + total, updated_at = clock_timestamp()
    WHERE id = p_merge_id AND total > 0;
    RETURN total;
END $$;

-- Changing the universe of an account queues it for the directory by itself.
DROP TRIGGER IF EXISTS trg_universe_merges_directory_sync ON universe_merges;
DROP FUNCTION IF EXISTS queue_directory_sync_after_merge();
