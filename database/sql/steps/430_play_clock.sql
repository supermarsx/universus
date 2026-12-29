-- Translate a duration on the game clock into UTC deadlines. Merge overlapping
-- windows before counting play time. Only clock-change days need minute slices.
-- Late jobs (for example after worker downtime) also wait for reopening.
CREATE OR REPLACE FUNCTION universe_is_held(p_universe_id bigint)
RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT EXISTS (SELECT 1 FROM universes WHERE id=p_universe_id AND
    (state='maintenance' OR CASE WHEN play_hours->>'pauseGameplay'='true'
     THEN universe_next_open_at(play_hours,statement_timestamp()) IS NOT NULL ELSE false END))
$$;

ALTER TABLE universes ADD COLUMN play_history JSONB NOT NULL DEFAULT '[]';
CREATE FUNCTION play_intervals(schedule jsonb, first_at timestamptz, last_at timestamptz)
RETURNS SETOF tstzrange LANGUAGE sql STABLE AS $$
WITH zone AS (SELECT schedule->>'timeZone' AS z),
slots AS (
 SELECT z, d + (win->>'start')::time AS a,
        d + (win->>'end')::time + CASE WHEN win->>'end' < win->>'start' THEN interval '1 day' ELSE interval '0' END AS b
 FROM zone CROSS JOIN LATERAL generate_series(-1,
   (last_at AT TIME ZONE z)::date - (first_at AT TIME ZONE z)::date) i
 CROSS JOIN LATERAL (SELECT (first_at AT TIME ZONE z)::date + i AS d) dates
 CROSS JOIN jsonb_array_elements(schedule->'windows') win
 WHERE win->'days' @> to_jsonb(extract(isodow FROM d)::int)
), bounds AS (
 SELECT *, ((a - interval '1 day') AT TIME ZONE z) + interval '24 hours' AS lo,
           ((b + interval '1 day') AT TIME ZONE z) - interval '24 hours' AS hi FROM slots
), pieces AS (
 SELECT tstzrange(lo,hi,'[)') r FROM bounds WHERE hi-lo=b-a
 UNION ALL
 SELECT tstzrange(t,t+interval '1 minute','[)') FROM
   (SELECT * FROM bounds WHERE hi-lo<>b-a) changed
 CROSS JOIN LATERAL generate_series(lo-interval '3 hours',hi+interval '3 hours',interval '1 minute') t
 WHERE t AT TIME ZONE z >= a AND t AT TIME ZONE z < b
)
SELECT unnest(range_agg(r * tstzrange(first_at,last_at,'[)'))) FROM pieces
WHERE r && tstzrange(first_at,last_at,'[)')
$$;

CREATE FUNCTION play_unpaused_deadline(schedule jsonb, started timestamptz, due timestamptz)
RETURNS timestamptz LANGUAGE plpgsql STABLE AS $$
BEGIN
 IF due IS NULL OR due<=started OR (schedule->>'pauseGameplay') IS DISTINCT FROM 'true' THEN RETURN due; END IF;
 RETURN started + COALESCE((SELECT sum(upper(r)-lower(r)) FROM play_intervals(schedule,started,due) r),interval '0');
END $$;

CREATE FUNCTION play_deadline(schedule jsonb, started timestamptz, due timestamptz)
RETURNS timestamptz LANGUAGE plpgsql STABLE AS $$
DECLARE
 remaining interval := due-started;
 cursor_at timestamptz := started;
 horizon timestamptz;
 slot tstzrange;
BEGIN
 IF due IS NULL OR due<=started OR (schedule->>'pauseGameplay') IS DISTINCT FROM 'true' THEN RETURN due; END IF;
 LOOP
   IF cursor_at > started + interval '1000 years' THEN
     RAISE EXCEPTION 'Duration exceeds supported play calendar';
   END IF;
   horizon := cursor_at + CASE WHEN remaining>interval '60 days' THEN interval '365 days' ELSE interval '14 days' END;
   FOR slot IN SELECT r FROM play_intervals(schedule,cursor_at,horizon) r ORDER BY lower(r) LOOP
     IF remaining < upper(slot)-lower(slot) THEN RETURN lower(slot)+remaining; END IF;
     remaining := remaining - (upper(slot)-lower(slot));
   END LOOP;
   cursor_at := horizon;
 END LOOP;
END $$;

-- Historic rates and boosts use the same timeline as base production. Editing
-- a schedule cannot retroactively credit or erase earlier production.
CREATE FUNCTION play_elapsed(world bigint, started timestamptz, due timestamptz)
RETURNS interval LANGUAGE plpgsql STABLE STRICT AS $$
DECLARE
 policy jsonb;
 history jsonb;
 entry jsonb;
 boundary timestamptz;
 elapsed interval := interval '0';
BEGIN
 IF due<=started THEN RETURN due-started; END IF;
 SELECT play_hours,play_history INTO policy,history FROM universes WHERE id=world;
 IF history='[]'::jsonb THEN
   RETURN play_unpaused_deadline(policy,started,due)-started;
 END IF;
 FOR entry IN SELECT value FROM jsonb_array_elements(history) WITH ORDINALITY h(value,n) ORDER BY n DESC LOOP
   boundary := (entry->>'until')::timestamptz;
   IF due>boundary THEN
     elapsed := elapsed + (play_unpaused_deadline(policy,greatest(started,boundary),due)-greatest(started,boundary));
     IF started>=boundary THEN RETURN elapsed; END IF;
     due := boundary;
   END IF;
   policy := entry->'schedule';
 END LOOP;
 RETURN elapsed + (play_unpaused_deadline(policy,started,due)-started);
END $$;

CREATE FUNCTION play_queue_world(q jsonb) RETURNS bigint LANGUAGE sql STABLE AS $$
 SELECT CASE WHEN q ? 'user_id' AND q->>'user_id' IS NOT NULL
 THEN (SELECT universe_id FROM users WHERE id=(q->>'user_id')::int)
 WHEN q->>'moon_id' IS NOT NULL THEN (SELECT universe_id FROM moons WHERE id=(q->>'moon_id')::int)
 ELSE (SELECT universe_id FROM planets WHERE id=(q->>'planet_id')::int) END
$$;

CREATE FUNCTION set_play_queue_time() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
 policy jsonb;
 world bigint;
 work_time interval;
 anchor_at timestamptz;
BEGIN
 IF NEW.status <> 'queued' OR NEW.paused_at IS NOT NULL OR pg_trigger_depth()>1 THEN RETURN NEW; END IF;
 IF TG_OP='UPDATE' AND OLD.status='queued' AND OLD.paused_at IS NULL AND NEW.start_time=OLD.start_time THEN
   IF TG_TABLE_NAME <> 'shipyard_queue' THEN RETURN NEW; END IF;
   IF NEW.delivered_quantity=OLD.delivered_quantity THEN RETURN NEW; END IF;
 END IF;
 world := play_queue_world(to_jsonb(NEW));
 SELECT play_hours INTO policy FROM universes WHERE id=world FOR SHARE;
 IF TG_OP='INSERT' OR OLD.status='waiting' THEN
   NEW.end_time := play_deadline(policy, NEW.start_time, NEW.end_time);
   IF TG_TABLE_NAME='shipyard_queue' THEN
     NEW.next_unit_at := play_deadline(policy,NEW.start_time,NEW.next_unit_at);
   END IF;
 ELSIF OLD.paused_at IS NOT NULL THEN
   anchor_at := OLD.paused_at + (NEW.start_time-OLD.start_time);
   NEW.end_time := play_deadline(policy,anchor_at,anchor_at+play_elapsed(world,OLD.paused_at,OLD.end_time));
   IF TG_TABLE_NAME='shipyard_queue' THEN
     NEW.next_unit_at := play_deadline(policy,anchor_at,anchor_at+play_elapsed(world,OLD.paused_at,OLD.next_unit_at));
   END IF;
 ELSIF TG_TABLE_NAME='shipyard_queue' THEN
   work_time := play_elapsed(world,NEW.start_time,NEW.end_time);
   anchor_at := greatest(NEW.start_time,least(statement_timestamp(),NEW.end_time));
   NEW.next_unit_at := play_deadline(policy,anchor_at,anchor_at + work_time *
       ((NEW.delivered_quantity+1)::double precision/NEW.quantity) - play_elapsed(world,NEW.start_time,anchor_at));
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER play_construction BEFORE INSERT OR UPDATE OF status,paused_at ON construction_queue FOR EACH ROW EXECUTE FUNCTION set_play_queue_time();
CREATE TRIGGER play_research BEFORE INSERT OR UPDATE OF status,paused_at ON research_queue FOR EACH ROW EXECUTE FUNCTION set_play_queue_time();
CREATE TRIGGER play_shipyard BEFORE INSERT OR UPDATE OF status,paused_at,delivered_quantity ON shipyard_queue FOR EACH ROW EXECUTE FUNCTION set_play_queue_time();

-- Store wall-clock deadlines so workers, the phalanx, incoming warnings and
-- the live journal all see the same instant. Fuel and speed stay in game seconds.
CREATE FUNCTION play_flight_times() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
 policy jsonb;
 flight interval;
 anchor_at timestamptz;
BEGIN
 IF NEW.status NOT IN ('outbound','holding','returning') THEN RETURN NEW; END IF;
 IF TG_OP='UPDATE' AND NEW.status=OLD.status AND NEW.arrives_at=OLD.arrives_at THEN
    RETURN NEW;
 END IF;
 SELECT play_hours INTO policy FROM universes WHERE id=NEW.universe_id FOR SHARE;
 IF (policy->>'pauseGameplay') IS DISTINCT FROM 'true' THEN RETURN NEW; END IF;
 IF TG_OP='INSERT' AND NEW.status='outbound' THEN
   flight := NEW.returns_at - NEW.arrives_at;
   NEW.arrives_at := play_deadline(policy,NEW.departed_at,NEW.arrives_at);
   IF NEW.acs_group_id IS NOT NULL THEN
     SELECT rendezvous_at INTO NEW.arrives_at FROM acs_groups WHERE id=NEW.acs_group_id AND universe_id=NEW.universe_id;
   END IF;
   NEW.phase_due_at := NEW.arrives_at;
   NEW.returns_at := play_deadline(policy,NEW.arrives_at,NEW.arrives_at+flight);
 ELSIF TG_OP='UPDATE' AND NEW.status='outbound' AND OLD.arrives_at<>NEW.arrives_at THEN
   -- The immutable launch guard has verified the new ACS rendezvous.
   NEW.returns_at := play_deadline(policy,NEW.arrives_at,NEW.returns_at);
 ELSIF TG_OP='UPDATE' AND NEW.status='holding' THEN
   NEW.phase_due_at := play_deadline(policy, NEW.arrives_at, NEW.arrives_at + NEW.hold_seconds * interval '1 second');
 ELSIF TG_OP='UPDATE' AND NEW.status='returning' THEN
   -- Ordinary returns are already projected at dispatch. A recall, an early
   -- departure or a failed one-way mission creates a fresh return leg.
   IF NEW.recalled_at IS NOT NULL OR NEW.returns_at IS DISTINCT FROM OLD.returns_at THEN
     anchor_at := COALESCE(NEW.recalled_at,statement_timestamp());
     NEW.returns_at := play_deadline(policy,anchor_at,NEW.returns_at);
   END IF;
   NEW.phase_due_at := NEW.returns_at;
 ELSE
   RETURN NEW;
 END IF;
 NEW.arrival_time := NEW.arrives_at AT TIME ZONE 'UTC';
 NEW.return_time := NEW.returns_at AT TIME ZONE 'UTC';
 RETURN NEW;
END $$;
CREATE TRIGGER zz_play_flight BEFORE INSERT OR UPDATE OF status,arrives_at ON fleets
FOR EACH ROW EXECUTE FUNCTION play_flight_times();

-- A planet abandonment can cut a stay short without changing fleet status.
CREATE OR REPLACE FUNCTION fleet_leaves_abandoned_planet() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 NEW.phase_due_at := clock_timestamp();
 NEW.returns_at := play_deadline((SELECT play_hours FROM universes WHERE id=NEW.universe_id),
     NEW.phase_due_at, NEW.phase_due_at + NEW.duration_seconds * interval '1 second');
 NEW.return_time := NEW.returns_at AT TIME ZONE 'UTC';
 NEW.retry_at := NULL;
 RETURN NEW;
END $$;

CREATE FUNCTION play_missile_time() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE policy jsonb;
BEGIN
 SELECT play_hours INTO policy FROM universes WHERE id=NEW.universe_id FOR SHARE;
 NEW.arrives_at := play_deadline(policy, NEW.launched_at,NEW.arrives_at);
 RETURN NEW;
END $$;
CREATE TRIGGER play_missile BEFORE INSERT ON missile_attacks
FOR EACH ROW WHEN (NEW.status='in_flight') EXECUTE FUNCTION play_missile_time();

-- The old immutable facts trigger checks all ordinary writes. Only a nested
-- schedule edit mirrors the newly projected due time into the outbound ETA.
CREATE FUNCTION mirror_flight_deadline() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.status='outbound' AND OLD.phase_due_at=OLD.arrives_at AND NEW.phase_due_at<>OLD.phase_due_at THEN
   NEW.arrives_at := NEW.phase_due_at;
   NEW.arrival_time := NEW.arrives_at AT TIME ZONE 'UTC';
 END IF;
 NEW.return_time := NEW.returns_at AT TIME ZONE 'UTC';
 RETURN NEW;
END $$;
CREATE TRIGGER zz_mirror_flight BEFORE UPDATE OF phase_due_at,returns_at ON fleets
FOR EACH ROW WHEN (pg_trigger_depth()>0 AND current_setting('universus.retiming_flights',true)='on')
EXECUTE FUNCTION mirror_flight_deadline();

CREATE FUNCTION reschedule_flights(world bigint, previous jsonb, upcoming jsonb)
RETURNS void LANGUAGE plpgsql AS $$
DECLARE
 anchor_at timestamptz := statement_timestamp();
BEGIN
 IF pg_trigger_depth()=0 THEN RAISE EXCEPTION 'A play clock update is required'; END IF;
 -- Lock joint attacks before their fleets, just like joining an attack.
 UPDATE acs_groups SET
    rendezvous_at=play_deadline(upcoming,anchor_at,play_unpaused_deadline(previous,anchor_at,rendezvous_at)),
    departure_window_end=play_deadline(upcoming,anchor_at,play_unpaused_deadline(previous,anchor_at,rendezvous_at)) AT TIME ZONE 'UTC'
 WHERE universe_id=world AND status='forming' AND rendezvous_at>anchor_at;
 PERFORM set_config('universus.retiming_flights','on',true);
 UPDATE fleets SET
    phase_due_at=play_deadline(upcoming,anchor_at,play_unpaused_deadline(previous,anchor_at,phase_due_at)),
    returns_at=play_deadline(upcoming,anchor_at,play_unpaused_deadline(previous,anchor_at,returns_at)),
    retry_at=play_deadline(upcoming,anchor_at,play_unpaused_deadline(previous,anchor_at,retry_at))
 WHERE universe_id=world AND status IN ('outbound','holding','returning')
   AND (phase_due_at>anchor_at OR returns_at>anchor_at OR retry_at>anchor_at);
 PERFORM set_config('universus.retiming_flights','off',true);
 UPDATE missile_attacks SET
    arrives_at=play_deadline(upcoming,anchor_at,play_unpaused_deadline(previous,anchor_at,arrives_at)),
    retry_at=play_deadline(upcoming,anchor_at,play_unpaused_deadline(previous,anchor_at,retry_at))
 WHERE universe_id=world AND status='in_flight' AND (arrives_at>anchor_at OR retry_at>anchor_at);
END $$;

CREATE FUNCTION change_play_clock() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
 anchor_at timestamptz := statement_timestamp();
BEGIN
 IF OLD.play_hours IS NOT DISTINCT FROM NEW.play_hours OR
    ((OLD.play_hours->>'pauseGameplay') IS DISTINCT FROM 'true' AND
     (NEW.play_hours->>'pauseGameplay') IS DISTINCT FROM 'true') THEN RETURN NEW; END IF;
 NEW.play_history := OLD.play_history || jsonb_build_array(jsonb_build_object('until',anchor_at,'schedule',OLD.play_hours));
 UPDATE construction_queue q SET end_time=play_deadline(NEW.play_hours,anchor_at,
    play_unpaused_deadline(OLD.play_hours,anchor_at,q.end_time))
 WHERE q.status='queued' AND q.paused_at IS NULL AND q.end_time>anchor_at AND play_queue_world(to_jsonb(q))=NEW.id;
 UPDATE research_queue q SET end_time=play_deadline(NEW.play_hours,anchor_at,
    play_unpaused_deadline(OLD.play_hours,anchor_at,q.end_time))
 WHERE q.status='queued' AND q.paused_at IS NULL AND q.end_time>anchor_at AND play_queue_world(to_jsonb(q))=NEW.id;
 UPDATE shipyard_queue q SET end_time=play_deadline(NEW.play_hours,anchor_at,
    play_unpaused_deadline(OLD.play_hours,anchor_at,q.end_time)),
    next_unit_at=play_deadline(NEW.play_hours,anchor_at,play_unpaused_deadline(OLD.play_hours,anchor_at,q.next_unit_at))
 WHERE q.status='queued' AND q.paused_at IS NULL AND q.end_time>anchor_at AND play_queue_world(to_jsonb(q))=NEW.id;
 PERFORM reschedule_flights(NEW.id, OLD.play_hours, NEW.play_hours);
 RETURN NEW;
END $$;
CREATE TRIGGER update_play_clock BEFORE UPDATE OF play_hours ON universes
FOR EACH ROW EXECUTE FUNCTION change_play_clock();
