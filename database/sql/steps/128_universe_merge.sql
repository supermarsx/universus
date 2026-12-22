-- Merging one universe into another (UNI-008 to UNI-010).

INSERT INTO notification_types
    (type_name, category, description, default_priority, icon, is_mandatory)
VALUES
    ('universe_merged', 'system', 'A merge of universes changed something of yours', 4, 'alert', TRUE)
ON CONFLICT (type_name) DO UPDATE SET is_mandatory = EXCLUDED.is_mandatory;

CREATE TABLE IF NOT EXISTS universe_merges (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    source_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE RESTRICT,
    target_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE RESTRICT,
    actor_user_id INTEGER,
    actor_universe_id BIGINT,
    plan JSONB NOT NULL,
    moved_rows JSONB,
    totals JSONB,
    started_xact XID8 NOT NULL DEFAULT pg_current_xact_id(),
    completed_at TIMESTAMPTZ,
    CHECK (source_id <> target_id)
);

-- Tables whose rows belong to a player or place of a universe and move with it.
-- Settings and history of the universe itself stay behind: its bonuses and the
-- times its speed changed would otherwise apply to planets of the other one.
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
          'universe_changes', 'communication_channel_policies',
          'gameplay_modifiers', 'production_rate_changes'
      )
    ORDER BY class.relname
$$;

CREATE OR REPLACE FUNCTION universe_row_counts(p_universe_id BIGINT)
RETURNS JSONB
LANGUAGE plpgsql
STABLE
AS $$
DECLARE
    member REGCLASS;
    found BIGINT;
    counts JSONB := '{}';
BEGIN
    FOR member IN SELECT universe_member_tables() LOOP
        EXECUTE format('SELECT COUNT(*) FROM %s WHERE universe_id = $1', member)
            INTO found USING p_universe_id;
        IF found > 0 THEN
            counts := counts || jsonb_build_object(member::TEXT, found);
        END IF;
    END LOOP;
    RETURN counts;
END $$;

-- Give every row of the source universe to the target, for one merge that the
-- calling transaction has started. Returns the number of rows per table.
--
-- Rows refer to each other by (universe, id), and many tables forbid changes
-- to a universe or to any stored fact. So the foreign keys wait until all rows
-- have moved, and are then checked, and the triggers of these tables rest
-- meanwhile. Both need the owner of the tables, hence SECURITY DEFINER. Other
-- sessions wait for the locks and never see this state. Any error undoes all.
CREATE OR REPLACE FUNCTION universe_move_rows(p_merge_id BIGINT)
RETURNS JSONB
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    source BIGINT;
    target BIGINT;
    members REGCLASS[];
    member REGCLASS;
    keys JSONB;
    triggers JSONB;
    item JSONB;
    moved BIGINT;
    counts JSONB := '{}';
    retention_before INTEGER;
    retention_setter INTEGER;
BEGIN
    SELECT source_id, target_id INTO source, target
    FROM universe_merges
    WHERE id = p_merge_id AND completed_at IS NULL AND moved_rows IS NULL
      AND started_xact = pg_current_xact_id();
    IF NOT FOUND THEN
        RAISE EXCEPTION 'no merge % is running in this transaction', p_merge_id
            USING ERRCODE = '55000';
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

    SELECT array_agg(name) INTO members FROM universe_member_tables() AS name;
    SELECT COALESCE(jsonb_agg(jsonb_build_object(
               'table', conrelid::REGCLASS::TEXT, 'name', conname)), '[]')
    INTO keys
    FROM pg_constraint AS key
    WHERE contype = 'f' AND NOT condeferrable AND conparentid = 0
      AND conrelid = ANY (members)
      AND confrelid <> 'universes'::REGCLASS
      AND EXISTS (
          SELECT 1 FROM pg_attribute
          WHERE attrelid = key.conrelid AND attnum = ANY (key.conkey)
            AND attname = 'universe_id'
      );
    SELECT COALESCE(jsonb_agg(jsonb_build_object(
               'table', tgrelid::REGCLASS::TEXT, 'name', tgname,
               'enable', CASE tgenabled WHEN 'A' THEN 'ENABLE ALWAYS'
                                        WHEN 'R' THEN 'ENABLE REPLICA'
                                        ELSE 'ENABLE' END)), '[]')
    INTO triggers
    FROM pg_trigger
    WHERE tgrelid = ANY (members) AND NOT tgisinternal AND tgenabled <> 'D';

    FOR item IN SELECT jsonb_array_elements(keys) LOOP
        EXECUTE format('ALTER TABLE %s ALTER CONSTRAINT %I DEFERRABLE INITIALLY DEFERRED',
                       item->>'table', item->>'name');
    END LOOP;
    FOR item IN SELECT jsonb_array_elements(triggers) LOOP
        EXECUTE format('ALTER TABLE %s DISABLE TRIGGER %I', item->>'table', item->>'name');
    END LOOP;
    SET CONSTRAINTS ALL DEFERRED;

    -- The latest retention setting of a universe applies. Moved rows are only
    -- history and must not change the one of the target.
    retention_before := privacy_evidence_retention_months(target);

    FOREACH member IN ARRAY members LOOP
        EXECUTE format('UPDATE %s SET universe_id = $1 WHERE universe_id = $2', member)
            USING target, source;
        GET DIAGNOSTICS moved = ROW_COUNT;
        IF moved > 0 THEN
            counts := counts || jsonb_build_object(member::TEXT, moved);
        END IF;
    END LOOP;

    SET CONSTRAINTS ALL IMMEDIATE;
    FOR item IN SELECT jsonb_array_elements(triggers) LOOP
        EXECUTE format('ALTER TABLE %s %s TRIGGER %I',
                       item->>'table', item->>'enable', item->>'name');
    END LOOP;
    FOR item IN SELECT jsonb_array_elements(keys) LOOP
        EXECUTE format('ALTER TABLE %s ALTER CONSTRAINT %I NOT DEFERRABLE',
                       item->>'table', item->>'name');
    END LOOP;

    IF privacy_evidence_retention_months(target) <> retention_before THEN
        SELECT changed_by_admin_id INTO retention_setter
        FROM privacy_retention_settings WHERE universe_id = target
        ORDER BY id DESC LIMIT 1;
        INSERT INTO privacy_retention_settings
            (universe_id, evidence_retention_months, changed_by_admin_id, reason_code)
        VALUES (target, retention_before, retention_setter, 'universe_merge');
    END IF;

    UPDATE universe_merges SET moved_rows = counts WHERE id = p_merge_id;
    RETURN counts;
END $$;
