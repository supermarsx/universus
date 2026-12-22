-- Migration 230: joint attacks, joint defence and the alliance depot (ACS-001 to ACS-012)
--
-- A group is a row of acs_groups and one member with one fleet per player. Who
-- leads it, and who has left it, follows from the state of the fleets: the
-- earliest member whose fleet is still on its way leads. A recall by the player
-- or by staff, or a fleet sent home, therefore changes nothing here.

-- ---------------------------------------------------------------------------
-- Groups
-- ---------------------------------------------------------------------------

ALTER TABLE acs_groups
    ADD COLUMN IF NOT EXISTS max_participants INTEGER NOT NULL DEFAULT 5;
ALTER TABLE acs_groups DROP CONSTRAINT IF EXISTS acs_groups_size_valid;
ALTER TABLE acs_groups ADD CONSTRAINT acs_groups_size_valid
    CHECK (max_participants BETWEEN 2 AND 16);
-- The window is that of the first fleet, which may fly longer than a day.
ALTER TABLE acs_groups DROP CONSTRAINT IF EXISTS acs_groups_schedule_valid;
ALTER TABLE acs_groups ADD CONSTRAINT acs_groups_schedule_valid CHECK (
    departure_window_end > departure_window_start
    AND schedule_generation >= 0
    AND (rendezvous_at IS NULL OR rendezvous_at > departure_window_start)
);
CREATE INDEX IF NOT EXISTS idx_acs_groups_forming ON acs_groups (id) WHERE status = 'forming';
CREATE INDEX IF NOT EXISTS idx_acs_group_members_user ON acs_group_members (user_id, group_id);

-- No universe: it is that of the group, so a merge has nothing to move.
CREATE TABLE IF NOT EXISTS acs_invitations (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    group_id INTEGER NOT NULL REFERENCES acs_groups(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    invited_by INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    status TEXT NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'accepted', 'declined', 'withdrawn')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    answered_at TIMESTAMPTZ,
    CONSTRAINT acs_invitations_answer_valid CHECK ((status = 'open') = (answered_at IS NULL)),
    CONSTRAINT acs_invitations_not_self CHECK (user_id <> invited_by),
    CONSTRAINT acs_invitations_once UNIQUE (group_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_acs_invitations_user ON acs_invitations (user_id, group_id);
CREATE INDEX IF NOT EXISTS idx_acs_invitations_sender ON acs_invitations (invited_by);
COMMENT ON TABLE acs_invitations IS
    'Who was asked into a joint attack, by whom, and the answer. Personal data of both.';

-- ACS-012. Every way out of an alliance deletes this row.
CREATE OR REPLACE FUNCTION acs_withdraw_invitations() RETURNS TRIGGER AS $$
BEGIN
    UPDATE acs_invitations SET status = 'withdrawn', answered_at = clock_timestamp()
    WHERE status = 'open' AND (user_id = OLD.user_id OR invited_by = OLD.user_id);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS alliance_leaver_invitations ON alliance_members;
CREATE TRIGGER alliance_leaver_invitations AFTER DELETE ON alliance_members
FOR EACH ROW EXECUTE FUNCTION acs_withdraw_invitations();

INSERT INTO notification_types (type_name, category, description, default_priority, icon) VALUES
    ('joint_attack_invitation', 'combat', 'You were invited to a joint attack', 3, 'fleet')
ON CONFLICT (type_name) DO NOTHING;

-- As in step 220, except that the owner of an attack on its way may turn it
-- into the first fleet of a group.
CREATE OR REPLACE FUNCTION protect_fleet_launch_facts()
RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    opens_group BOOLEAN := FALSE;
BEGIN
    IF OLD.mission_type = 'attack' AND NEW.mission_type = 'acs_attack'
       AND OLD.acs_group_id IS NULL AND NEW.acs_group_id IS NOT NULL
       AND OLD.status = 'outbound' AND NEW.status = 'outbound' THEN
        opens_group := EXISTS (
            SELECT 1 FROM acs_groups AS acs
            WHERE acs.id = NEW.acs_group_id AND acs.universe_id = OLD.universe_id
              AND acs.creator_id = OLD.user_id AND acs.status = 'forming'
              AND acs.mission_type = 'attack' AND acs.target_kind = OLD.target_kind
              AND acs.target_galaxy = OLD.target_galaxy
              AND acs.target_system = OLD.target_system
              AND acs.target_position = OLD.target_position
              AND acs.rendezvous_at = OLD.arrives_at
        );
    END IF;
    IF OLD.universe_id IS DISTINCT FROM NEW.universe_id
       OR OLD.user_id IS DISTINCT FROM NEW.user_id
       OR OLD.command_id IS DISTINCT FROM NEW.command_id
       OR OLD.request_fingerprint IS DISTINCT FROM NEW.request_fingerprint
       OR OLD.resolution_seed IS DISTINCT FROM NEW.resolution_seed
       OR (OLD.mission_type IS DISTINCT FROM NEW.mission_type AND NOT opens_group)
       OR OLD.ships IS DISTINCT FROM NEW.ships
       OR OLD.origin_kind IS DISTINCT FROM NEW.origin_kind
       OR ((OLD.origin_planet_id IS DISTINCT FROM NEW.origin_planet_id
            OR OLD.origin_moon_id IS DISTINCT FROM NEW.origin_moon_id)
           AND NOT (NEW.origin_planet_id IS NULL AND NEW.origin_moon_id IS NULL
                    AND planet_is_abandoned(OLD.origin_planet_id)))
       OR OLD.origin_galaxy IS DISTINCT FROM NEW.origin_galaxy
       OR OLD.origin_system IS DISTINCT FROM NEW.origin_system
       OR OLD.origin_position IS DISTINCT FROM NEW.origin_position
       OR OLD.target_kind IS DISTINCT FROM NEW.target_kind
       OR ((OLD.target_planet_id IS DISTINCT FROM NEW.target_planet_id
            OR OLD.target_moon_id IS DISTINCT FROM NEW.target_moon_id
            OR OLD.target_abandoned IS DISTINCT FROM NEW.target_abandoned)
           AND NOT (NEW.target_planet_id IS NULL AND NEW.target_moon_id IS NULL
                    AND NEW.target_abandoned
                    AND planet_is_abandoned(OLD.target_planet_id)))
       OR OLD.target_galaxy IS DISTINCT FROM NEW.target_galaxy
       OR OLD.target_system IS DISTINCT FROM NEW.target_system
       OR OLD.target_position IS DISTINCT FROM NEW.target_position
       OR (OLD.acs_group_id IS DISTINCT FROM NEW.acs_group_id AND NOT opens_group)
       OR OLD.distance IS DISTINCT FROM NEW.distance
       OR OLD.fleet_speed IS DISTINCT FROM NEW.fleet_speed
       OR OLD.duration_seconds IS DISTINCT FROM NEW.duration_seconds
       OR OLD.hold_seconds IS DISTINCT FROM NEW.hold_seconds
       OR OLD.movement_fuel_consumed IS DISTINCT FROM NEW.movement_fuel_consumed
       OR OLD.holding_fuel_consumed IS DISTINCT FROM NEW.holding_fuel_consumed
       OR OLD.fuel_consumed IS DISTINCT FROM NEW.fuel_consumed
       OR OLD.cargo_capacity IS DISTINCT FROM NEW.cargo_capacity
       OR OLD.launched_cargo_metal IS DISTINCT FROM NEW.launched_cargo_metal
       OR OLD.launched_cargo_crystal IS DISTINCT FROM NEW.launched_cargo_crystal
       OR OLD.launched_cargo_deuterium IS DISTINCT FROM NEW.launched_cargo_deuterium
       OR OLD.departed_at IS DISTINCT FROM NEW.departed_at
       OR OLD.unadjusted_arrives_at IS DISTINCT FROM NEW.unadjusted_arrives_at
       OR OLD.applied_universe_speed IS DISTINCT FROM NEW.applied_universe_speed
       OR OLD.applied_speed_percent IS DISTINCT FROM NEW.applied_speed_percent
       OR OLD.applied_fuel_multiplier_milli IS DISTINCT FROM NEW.applied_fuel_multiplier_milli
       OR OLD.applied_cargo_multiplier_milli IS DISTINCT FROM NEW.applied_cargo_multiplier_milli
       OR OLD.applied_max_galaxies IS DISTINCT FROM NEW.applied_max_galaxies
       OR OLD.applied_max_systems IS DISTINCT FROM NEW.applied_max_systems
       OR OLD.applied_max_positions IS DISTINCT FROM NEW.applied_max_positions
    THEN
        RAISE EXCEPTION 'fleet launch facts are immutable';
    END IF;
    IF OLD.arrives_at IS DISTINCT FROM NEW.arrives_at THEN
        IF OLD.status <> 'outbound'
           OR OLD.mission_type NOT IN ('acs_attack', 'acs_join')
           OR OLD.acs_group_id IS NULL
           OR OLD.arrival_resolved_at IS NOT NULL
           OR OLD.recalled_at IS NOT NULL
           OR NEW.arrives_at < OLD.arrives_at
           OR NEW.arrival_time IS DISTINCT FROM (NEW.arrives_at AT TIME ZONE 'UTC')
           OR NEW.phase_due_at IS DISTINCT FROM NEW.arrives_at
           OR NEW.returns_at IS DISTINCT FROM
                (NEW.arrives_at + make_interval(secs => NEW.duration_seconds::DOUBLE PRECISION))
           OR NEW.return_time IS DISTINCT FROM (NEW.returns_at AT TIME ZONE 'UTC')
           OR NOT EXISTS (
                SELECT 1 FROM acs_groups AS acs
                WHERE acs.universe_id = OLD.universe_id
                  AND acs.id = OLD.acs_group_id
                  AND acs.status = 'forming'
                  AND acs.rendezvous_at = NEW.arrives_at
                  AND acs.schedule_generation = NEW.acs_schedule_generation
           )
        THEN
            RAISE EXCEPTION 'ACS rendezvous may only move forward to the locked group schedule';
        END IF;
    END IF;
    IF NEW.phase_generation < OLD.phase_generation
       OR NEW.claim_attempt < OLD.claim_attempt
       OR NEW.acs_schedule_generation < OLD.acs_schedule_generation
       OR (OLD.arrival_resolved_at IS NOT NULL
           AND OLD.arrival_resolved_at IS DISTINCT FROM NEW.arrival_resolved_at)
       OR (OLD.hold_resolved_at IS NOT NULL
           AND OLD.hold_resolved_at IS DISTINCT FROM NEW.hold_resolved_at)
       OR (OLD.return_resolved_at IS NOT NULL
           AND OLD.return_resolved_at IS DISTINCT FROM NEW.return_resolved_at)
       OR (OLD.recalled_at IS NOT NULL
           AND OLD.recalled_at IS DISTINCT FROM NEW.recalled_at)
       OR (OLD.terminal_at IS NOT NULL
           AND OLD.terminal_at IS DISTINCT FROM NEW.terminal_at)
       OR (OLD.status = 'outbound'
           AND NEW.status NOT IN ('outbound', 'holding', 'returning', 'completed', 'destroyed'))
       OR (OLD.status = 'holding'
           AND NEW.status NOT IN ('holding', 'returning', 'completed', 'destroyed'))
       OR (OLD.status = 'returning'
           AND NEW.status NOT IN ('returning', 'completed', 'destroyed'))
       OR (OLD.status IN ('completed', 'destroyed', 'legacy_unclassified')
           AND OLD.status IS DISTINCT FROM NEW.status)
    THEN
        RAISE EXCEPTION 'fleet lifecycle state cannot regress';
    END IF;
    RETURN NEW;
END $$;

-- A holding fleet whose planet was given up leaves at once with what it has, not
-- at the end of its stay (PLN-009). The next look of the scheduler sends it.
CREATE OR REPLACE FUNCTION fleet_leaves_abandoned_planet() RETURNS TRIGGER AS $$
BEGIN
    NEW.phase_due_at := clock_timestamp();
    NEW.returns_at := NEW.phase_due_at
        + make_interval(secs => NEW.duration_seconds::DOUBLE PRECISION);
    NEW.return_time := NEW.returns_at AT TIME ZONE 'UTC';
    NEW.retry_at := NULL;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS fleet_leaves_abandoned_planet ON fleets;
CREATE TRIGGER fleet_leaves_abandoned_planet BEFORE UPDATE OF target_abandoned ON fleets
FOR EACH ROW WHEN (
    NEW.target_abandoned AND NOT OLD.target_abandoned AND NEW.status = 'holding'
) EXECUTE FUNCTION fleet_leaves_abandoned_planet();
CREATE INDEX IF NOT EXISTS idx_fleets_holding_at_planet
    ON fleets (target_planet_id) WHERE status = 'holding';

-- ---------------------------------------------------------------------------
-- Who fought in a battle
-- ---------------------------------------------------------------------------

-- Steps 146 and 226 tell the two players named in the report. This tells the
-- others, in the same transaction and once each.
CREATE OR REPLACE FUNCTION combat_participant_told() RETURNS TRIGGER AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM messages
               WHERE combat_report_id = NEW.report_id AND to_user_id = NEW.user_id) THEN
        RETURN NULL;
    END IF;
    INSERT INTO messages (to_user_id, subject, content, message_type, combat_report_id)
    VALUES (NEW.user_id, '', '', 'combat_report', NEW.report_id);
    INSERT INTO live_events (user_id, event_type, payload)
    VALUES (NEW.user_id, 'battle.fought', jsonb_build_object('reportId', NEW.report_id));
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS combat_participant_told ON combat_report_participants;
CREATE TRIGGER combat_participant_told AFTER INSERT ON combat_report_participants
FOR EACH ROW EXECUTE FUNCTION combat_participant_told();

-- ---------------------------------------------------------------------------
-- Alliance depot
-- ---------------------------------------------------------------------------

-- What the owner of a planet gave a fleet that holds there. The planet is a plain
-- number: the record outlives an abandoned colony.
CREATE TABLE IF NOT EXISTS alliance_depot_supplies (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    host_user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    guest_user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    planet_id INTEGER NOT NULL,
    fleet_id INTEGER NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    command_id TEXT NOT NULL CHECK (char_length(command_id) BETWEEN 1 AND 128),
    deuterium BIGINT NOT NULL CHECK (deuterium > 0),
    hold_seconds BIGINT NOT NULL CHECK (hold_seconds BETWEEN 1 AND 172800),
    supplied_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    CONSTRAINT alliance_depot_supplies_once UNIQUE (host_user_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_alliance_depot_supplies_planet
    ON alliance_depot_supplies (planet_id, supplied_at DESC);
CREATE INDEX IF NOT EXISTS idx_alliance_depot_supplies_guest
    ON alliance_depot_supplies (guest_user_id);
CREATE INDEX IF NOT EXISTS idx_alliance_depot_supplies_fleet
    ON alliance_depot_supplies (fleet_id);
COMMENT ON TABLE alliance_depot_supplies IS
    'Deuterium from an alliance depot to a holding fleet. Personal data of host and guest. Step 34 made alliance_depot_sessions, which nothing uses.';

-- ---------------------------------------------------------------------------
-- Hints for open windows (step 226)
-- ---------------------------------------------------------------------------

-- For the members and for those with an open invitation, and for nobody else.
CREATE OR REPLACE FUNCTION live_acs_group(p_group_id INTEGER) RETURNS VOID AS $$
    INSERT INTO live_events (user_id, event_type, payload)
    SELECT concerned.user_id, 'acs.changed', jsonb_build_object('groupId', p_group_id)
    FROM (SELECT user_id FROM acs_group_members WHERE group_id = p_group_id
          UNION
          SELECT user_id FROM acs_invitations
          WHERE group_id = p_group_id AND status = 'open') AS concerned;
$$ LANGUAGE SQL;

-- The argument is the column with the group.
CREATE OR REPLACE FUNCTION live_acs_changed() RETURNS TRIGGER AS $$
BEGIN
    PERFORM live_acs_group((to_jsonb(NEW) ->> TG_ARGV[0])::INTEGER);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE OR REPLACE TRIGGER live_acs_joined AFTER INSERT ON acs_group_members
FOR EACH ROW EXECUTE FUNCTION live_acs_changed('group_id');
CREATE OR REPLACE TRIGGER live_acs_ended AFTER UPDATE OF status ON acs_groups
FOR EACH ROW WHEN (OLD.status IS DISTINCT FROM NEW.status)
EXECUTE FUNCTION live_acs_changed('id');
CREATE OR REPLACE TRIGGER live_acs_invited AFTER INSERT OR UPDATE OF status ON acs_invitations
FOR EACH ROW EXECUTE FUNCTION
    live_row_changed('acs.changed', 'user_id', 'groupId', 'group_id');
CREATE OR REPLACE TRIGGER live_acs_answered AFTER INSERT OR UPDATE OF status ON acs_invitations
FOR EACH ROW EXECUTE FUNCTION
    live_row_changed('acs.changed', 'invited_by', 'groupId', 'group_id');

-- A fleet has left a group that goes on. When the battle is fought the group
-- has ended first, and says so once.
CREATE OR REPLACE FUNCTION live_acs_fleet_left() RETURNS TRIGGER AS $$
BEGIN
    PERFORM live_acs_group(id) FROM acs_groups
    WHERE id = NEW.acs_group_id AND status = 'forming';
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE OR REPLACE TRIGGER live_acs_fleet_left AFTER UPDATE OF status ON fleets
FOR EACH ROW WHEN (
    NEW.acs_group_id IS NOT NULL AND OLD.status = 'outbound' AND NEW.status <> 'outbound'
) EXECUTE FUNCTION live_acs_fleet_left();

-- Who sees a hostile fleet coming (FLT-021): the owner of the target, and allies
-- whose ships hold at the same place (after the loss of a moon, at its planet).
-- Not for spies, who are reported when they arrive (ESP-005).
CREATE OR REPLACE FUNCTION hostile_fleet_watchers(p_fleet_id INTEGER)
RETURNS SETOF INTEGER LANGUAGE SQL STABLE AS $$
    SELECT watcher.user_id
    FROM fleets AS attack
    JOIN planets AS planet ON planet.id = attack.target_planet_id
    LEFT JOIN moons AS aim ON aim.id = attack.target_moon_id AND aim.destroyed_at IS NULL
    CROSS JOIN LATERAL (
        SELECT planet.user_id
        UNION
        SELECT guest.user_id FROM fleets AS guest
        LEFT JOIN moons AS stand
          ON stand.id = guest.target_moon_id AND stand.destroyed_at IS NULL
        WHERE guest.target_planet_id = attack.target_planet_id AND guest.status = 'holding'
          AND guest.mission_type = 'acs_defend' AND stand.id IS NOT DISTINCT FROM aim.id
    ) AS watcher
    WHERE attack.id = p_fleet_id AND watcher.user_id <> attack.user_id
      AND attack.mission_type IN ('attack', 'acs_attack', 'acs_join', 'destroy')
$$;

-- A hostile fleet was delayed, turned round or arrived. No details: the list is
-- read again.
CREATE OR REPLACE FUNCTION live_incoming_changed() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (user_id, event_type)
    SELECT watcher, 'incoming.changed' FROM hostile_fleet_watchers(NEW.id) AS watcher;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
-- One was sent. The owner of the target gets a notice, whose own hint is enough.
-- Guests get none, nor does an owner who has switched it off. Known at the commit.
CREATE OR REPLACE FUNCTION live_incoming_added() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (user_id, event_type)
    SELECT watcher, 'incoming.changed' FROM hostile_fleet_watchers(NEW.id) AS watcher
    WHERE NOT EXISTS (
        SELECT 1 FROM notifications
        WHERE user_id = watcher AND reference_type = 'fleet' AND reference_id = NEW.id
          AND is_archived IS NOT TRUE);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS live_incoming_added ON fleets;
CREATE CONSTRAINT TRIGGER live_incoming_added AFTER INSERT ON fleets
DEFERRABLE INITIALLY DEFERRED
FOR EACH ROW WHEN (NEW.status = 'outbound') EXECUTE FUNCTION live_incoming_added();
CREATE OR REPLACE TRIGGER live_incoming_changed AFTER UPDATE OF status, arrives_at ON fleets
FOR EACH ROW WHEN (
    OLD.status = 'outbound'
    AND (NEW.status <> 'outbound' OR OLD.arrives_at IS DISTINCT FROM NEW.arrives_at)
) EXECUTE FUNCTION live_incoming_changed();
