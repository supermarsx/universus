-- Refused staff requests in the audit log, without a way to fill it (ADM-014).
--
-- Per account, route and reason the first five refusals of an hour are entries
-- of their own. The rest of that hour is counted here and becomes one entry with
-- the number, written by the next refusal or by the scheduler. The first refusal
-- of each route always gets its entry; the others share 100 per account and hour.

CREATE TABLE IF NOT EXISTS staff_refusal_counts (
    source TEXT NOT NULL,
    actor_user_id INTEGER NOT NULL,
    -- The route with its placeholders, so that other numbers in the path are no
    -- other route.
    route TEXT NOT NULL CHECK (char_length(route) BETWEEN 1 AND 200),
    refusal TEXT NOT NULL CHECK (char_length(refusal) BETWEEN 1 AND 100),
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    written INTEGER NOT NULL DEFAULT 1 CHECK (written >= 1),
    repeated BIGINT NOT NULL DEFAULT 0 CHECK (repeated >= 0),
    first_repeated_at TIMESTAMPTZ,
    last_repeated_at TIMESTAMPTZ,
    client_address TEXT CHECK (char_length(client_address) <= 45),
    PRIMARY KEY (actor_user_id, source, route, refusal)
);
CREATE INDEX IF NOT EXISTS idx_staff_refusal_counts_time ON staff_refusal_counts (started_at);
COMMENT ON TABLE staff_refusal_counts IS
    'Refusals of the current hour that have no entry of their own in staff_audit_log yet.';

CREATE OR REPLACE FUNCTION staff_role_names(p_user INTEGER)
RETURNS TEXT[]
LANGUAGE sql STABLE
AS $$
    SELECT ARRAY(
        SELECT DISTINCT roles.name::TEXT FROM staff_role_grants AS held
        JOIN roles ON roles.id = held.role_id
        WHERE held.user_id = p_user AND (held.expires_at IS NULL OR held.expires_at > now())
        ORDER BY 1);
$$;

-- Turns one count into its entry and forgets it.
CREATE OR REPLACE FUNCTION staff_refusals_close_one(p_count staff_refusal_counts)
RETURNS VOID
LANGUAGE plpgsql
AS $$
BEGIN
    IF p_count.repeated > 0 THEN
        INSERT INTO staff_audit_log (
            source, actor_user_id, actor_roles, action, target_type, target_id,
            after_state, result, refusal, client_address
        ) VALUES (
            p_count.source, p_count.actor_user_id, staff_role_names(p_count.actor_user_id),
            'route.refused', 'route', p_count.route,
            jsonb_build_object(
                'repeated', p_count.repeated,
                'fromUnix', EXTRACT(EPOCH FROM p_count.first_repeated_at)::BIGINT,
                'untilUnix', EXTRACT(EPOCH FROM p_count.last_repeated_at)::BIGINT),
            'refused', p_count.refusal, p_count.client_address);
    END IF;
    DELETE FROM staff_refusal_counts
    WHERE actor_user_id = p_count.actor_user_id AND source = p_count.source
      AND route = p_count.route AND refusal = p_count.refusal;
END;
$$;

CREATE OR REPLACE FUNCTION staff_refusal_record(
    p_source TEXT, p_user INTEGER, p_route TEXT, p_path TEXT, p_refusal TEXT, p_address TEXT
)
RETURNS VOID
LANGUAGE plpgsql
AS $$
DECLARE
    seen staff_refusal_counts;
    entries BIGINT;
BEGIN
    -- One account waits only for itself.
    PERFORM pg_advisory_xact_lock(761488214, p_user);
    SELECT * INTO seen FROM staff_refusal_counts
    WHERE actor_user_id = p_user AND source = p_source AND route = p_route AND refusal = p_refusal
    FOR UPDATE;
    IF FOUND AND seen.started_at <= now() - interval '1 hour' THEN
        PERFORM staff_refusals_close_one(seen);
        seen := NULL;
    END IF;
    IF seen.route IS NULL THEN
        INSERT INTO staff_refusal_counts (source, actor_user_id, route, refusal)
        VALUES (p_source, p_user, p_route, p_refusal);
    ELSE
        SELECT SUM(written) INTO entries FROM staff_refusal_counts
        WHERE actor_user_id = p_user AND started_at > now() - interval '1 hour';
        IF seen.written >= 5 OR entries >= 100 THEN
            UPDATE staff_refusal_counts
            SET repeated = repeated + 1,
                first_repeated_at = COALESCE(first_repeated_at, clock_timestamp()),
                last_repeated_at = clock_timestamp(),
                client_address = p_address
            WHERE actor_user_id = p_user AND source = p_source AND route = p_route
              AND refusal = p_refusal;
            RETURN;
        END IF;
        UPDATE staff_refusal_counts SET written = written + 1
        WHERE actor_user_id = p_user AND source = p_source AND route = p_route
          AND refusal = p_refusal;
    END IF;
    INSERT INTO staff_audit_log (
        source, actor_user_id, actor_roles, action, target_type, target_id,
        result, refusal, client_address
    ) VALUES (
        p_source, p_user, staff_role_names(p_user), 'route.refused', 'route', left(p_path, 200),
        'refused', p_refusal, p_address);
END;
$$;

-- For the scheduler. Returns how many counts were closed.
CREATE OR REPLACE FUNCTION staff_refusals_close(p_limit BIGINT)
RETURNS BIGINT
LANGUAGE plpgsql
AS $$
DECLARE
    old staff_refusal_counts;
    closed BIGINT := 0;
BEGIN
    FOR old IN
        SELECT * FROM staff_refusal_counts WHERE started_at <= now() - interval '1 hour'
        ORDER BY started_at LIMIT p_limit FOR UPDATE SKIP LOCKED
    LOOP
        PERFORM staff_refusals_close_one(old);
        closed := closed + 1;
    END LOOP;
    RETURN closed;
END;
$$;
