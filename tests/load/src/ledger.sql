-- The books of a load run. Only ever applied to a disposable test database.
--
-- Triggers write down every change of every place that holds something of value,
-- with the number of the transaction. What comes from outside or leaves the game
-- (production, fuel, finished orders, battles) is written down from the row that
-- is the evidence for it. So the sum over one transaction has to be zero, and
-- nothing of the program's own arithmetic is used to tell.
--
-- Signs: more in a place is positive. What left the game is positive too, and
-- what came from outside negative.

-- Functions name others that come further down.
SET check_function_bodies = off;

CREATE SCHEMA load_ledger;

CREATE TABLE load_ledger.stock (
    id BIGSERIAL PRIMARY KEY,
    tx BIGINT NOT NULL DEFAULT pg_current_xact_id()::TEXT::BIGINT,
    account TEXT NOT NULL,
    place BIGINT,
    metal NUMERIC NOT NULL,
    crystal NUMERIC NOT NULL,
    deuterium NUMERIC NOT NULL
);
-- Match a moon raid to its exact debit without scanning the whole run.
CREATE INDEX moon_debits ON load_ledger.stock (tx, place) WHERE account = 'moon';
CREATE TABLE load_ledger.units (
    id BIGSERIAL PRIMARY KEY,
    tx BIGINT NOT NULL DEFAULT pg_current_xact_id()::TEXT::BIGINT,
    account TEXT NOT NULL,
    place BIGINT,
    unit TEXT NOT NULL,
    amount NUMERIC NOT NULL
);
CREATE TABLE load_ledger.dark_matter (
    id BIGSERIAL PRIMARY KEY,
    tx BIGINT NOT NULL DEFAULT pg_current_xact_id()::TEXT::BIGINT,
    account TEXT NOT NULL,
    user_id INTEGER NOT NULL,
    amount NUMERIC NOT NULL
);
-- Each time the program added production: the state before, and the new stock.
CREATE TABLE load_ledger.production (
    id BIGSERIAL PRIMARY KEY,
    tx BIGINT NOT NULL DEFAULT pg_current_xact_id()::TEXT::BIGINT,
    at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    planet_id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    from_time TIMESTAMPTZ NOT NULL,
    to_time TIMESTAMPTZ NOT NULL,
    levels INTEGER[] NOT NULL,      -- metal, crystal, deuterium, solar, fusion, 3 stores
    satellites BIGINT NOT NULL,
    temperature INTEGER NOT NULL,
    energy_technology INTEGER NOT NULL,
    before DOUBLE PRECISION[] NOT NULL,
    after DOUBLE PRECISION[] NOT NULL
);
-- A stock below zero, at any moment and not only at the end.
CREATE TABLE load_ledger.below_zero (
    tx BIGINT NOT NULL DEFAULT pg_current_xact_id()::TEXT::BIGINT,
    place TEXT NOT NULL,
    id BIGINT NOT NULL,
    contents JSONB NOT NULL
);

CREATE FUNCTION load_ledger.note(
    p_account TEXT, p_place BIGINT, p_metal NUMERIC, p_crystal NUMERIC, p_deuterium NUMERIC
) RETURNS VOID LANGUAGE sql AS $$
    INSERT INTO load_ledger.stock (account, place, metal, crystal, deuterium)
    SELECT p_account, p_place, COALESCE(p_metal, 0), COALESCE(p_crystal, 0),
           COALESCE(p_deuterium, 0)
    WHERE (COALESCE(p_metal, 0), COALESCE(p_crystal, 0), COALESCE(p_deuterium, 0)) <> (0, 0, 0)
$$;

-- Units in the form {"cruiser": 3}.
CREATE FUNCTION load_ledger.note_units(
    p_account TEXT, p_place BIGINT, p_units JSONB, p_sign INTEGER
) RETURNS VOID LANGUAGE sql AS $$
    INSERT INTO load_ledger.units (account, place, unit, amount)
    SELECT p_account, p_place, key, p_sign * value::NUMERIC
    FROM jsonb_each_text(CASE WHEN jsonb_typeof(p_units) = 'object' THEN p_units ELSE '{}' END)
    WHERE value::NUMERIC <> 0
$$;

CREATE FUNCTION load_ledger.is_unit(p_name TEXT) RETURNS BOOLEAN LANGUAGE sql IMMUTABLE AS $$
    SELECT p_name = ANY (ARRAY[
        'small_cargo', 'large_cargo', 'light_fighter', 'heavy_fighter', 'cruiser', 'battleship',
        'battlecruiser', 'bomber', 'destroyer', 'deathstar', 'colony_ship', 'recycler',
        'salvager', 'surveyor', 'excavator',
        'espionage_probe', 'solar_satellite', 'rocket_launcher', 'light_laser', 'heavy_laser',
        'gauss_cannon', 'ion_cannon', 'plasma_turret', 'small_shield_dome', 'large_shield_dome',
        'anti_ballistic_missile', 'interplanetary_missile'])
$$;

-- Planets and moons ----------------------------------------------------------

CREATE FUNCTION load_ledger.site_stock() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE
    kind TEXT := TG_ARGV[0];
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM load_ledger.note(kind, NEW.id, NEW.metal, NEW.crystal, NEW.deuterium);
        -- Only a first planet is a gift. A colony has what its fleet brought.
        IF kind = 'planet' AND NOT EXISTS (
            SELECT 1 FROM planets WHERE user_id = NEW.user_id AND id <> NEW.id) THEN
            PERFORM load_ledger.note('granted', NEW.id, -NEW.metal, -NEW.crystal, -NEW.deuterium);
        END IF;
        RETURN NULL;
    ELSIF TG_OP = 'DELETE' THEN
        PERFORM load_ledger.note(kind, OLD.id, -OLD.metal, -OLD.crystal, -OLD.deuterium);
        PERFORM load_ledger.note('given up', OLD.id, OLD.metal, OLD.crystal, OLD.deuterium);
        RETURN NULL;
    END IF;
    PERFORM load_ledger.note(kind, NEW.id,
        COALESCE(NEW.metal, 0) - COALESCE(OLD.metal, 0),
        COALESCE(NEW.crystal, 0) - COALESCE(OLD.crystal, 0),
        COALESCE(NEW.deuterium, 0) - COALESCE(OLD.deuterium, 0));
    IF LEAST(NEW.metal, NEW.crystal, NEW.deuterium) < 0 THEN
        INSERT INTO load_ledger.below_zero (place, id, contents)
        VALUES (kind, NEW.id, jsonb_build_array(NEW.metal, NEW.crystal, NEW.deuterium));
    END IF;
    IF kind = 'moon' THEN
        IF (to_jsonb(NEW) -> 'destroyed_at') <> 'null'::JSONB
           AND (to_jsonb(OLD) -> 'destroyed_at') = 'null'::JSONB THEN
            PERFORM load_ledger.note('given up', OLD.id, OLD.metal, OLD.crystal, OLD.deuterium);
        END IF;
    END IF;
    RETURN NULL;
END $$;

-- Apart, because only planets produce. The time of the last update moves only
-- when production is added.
CREATE FUNCTION load_ledger.planet_produced() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    PERFORM load_ledger.note('produced', NEW.id,
        COALESCE(OLD.metal, 0) - COALESCE(NEW.metal, 0),
        COALESCE(OLD.crystal, 0) - COALESCE(NEW.crystal, 0),
        COALESCE(OLD.deuterium, 0) - COALESCE(NEW.deuterium, 0));
    INSERT INTO load_ledger.production
        (planet_id, user_id, from_time, to_time, levels, satellites, temperature,
         energy_technology, before, after)
    SELECT NEW.id, NEW.user_id, OLD.last_resource_update, NEW.last_resource_update,
           ARRAY[COALESCE(OLD.metal_mine, 0), COALESCE(OLD.crystal_mine, 0),
                 COALESCE(OLD.deuterium_synthesizer, 0), COALESCE(OLD.solar_plant, 0),
                 COALESCE(OLD.fusion_reactor, 0), COALESCE(OLD.metal_storage, 0),
                 COALESCE(OLD.crystal_storage, 0), COALESCE(OLD.deuterium_tank, 0)],
           COALESCE(OLD.solar_satellite, 0), OLD.temperature,
           COALESCE((SELECT energy_technology FROM research WHERE user_id = NEW.user_id), 0),
           ARRAY[COALESCE(OLD.metal, 0) + OLD.metal_production_remainder,
                 COALESCE(OLD.crystal, 0) + OLD.crystal_production_remainder,
                 COALESCE(OLD.deuterium, 0) + OLD.deuterium_production_remainder],
           ARRAY[COALESCE(NEW.metal, 0) + NEW.metal_production_remainder,
                 COALESCE(NEW.crystal, 0) + NEW.crystal_production_remainder,
                 COALESCE(NEW.deuterium, 0) + NEW.deuterium_production_remainder];
    RETURN NULL;
END $$;

CREATE FUNCTION load_ledger.site_units() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE
    kind TEXT := TG_ARGV[0];
    before JSONB := CASE WHEN TG_OP = 'INSERT' THEN '{}' ELSE to_jsonb(OLD) END;
    after JSONB := CASE WHEN TG_OP = 'DELETE' THEN '{}' ELSE to_jsonb(NEW) END;
    site BIGINT := COALESCE(after ->> 'id', before ->> 'id')::BIGINT;
    changes JSONB;
BEGIN
    SELECT jsonb_object_agg(name, amount) INTO changes FROM (
        SELECT name, COALESCE((after ->> name)::BIGINT, 0) - COALESCE((before ->> name)::BIGINT, 0)
               AS amount
        FROM jsonb_object_keys(before || after) AS name WHERE load_ledger.is_unit(name)
    ) AS differences WHERE amount <> 0;
    PERFORM load_ledger.note_units(kind, site, changes, 1);
    IF TG_OP = 'INSERT' THEN
        PERFORM load_ledger.note_units('granted', site, changes, -1);
    ELSIF TG_OP = 'DELETE' OR (kind = 'moon' AND after ->> 'destroyed_at' IS NOT NULL
                                             AND before ->> 'destroyed_at' IS NULL) THEN
        PERFORM load_ledger.note_units('given up', site, changes, -1);
    END IF;
    IF EXISTS (SELECT 1 FROM jsonb_each_text(after)
               WHERE load_ledger.is_unit(key) AND value::BIGINT < 0) THEN
        INSERT INTO load_ledger.below_zero (place, id, contents) VALUES (kind, site, after);
    END IF;
    RETURN NULL;
END $$;

CREATE TRIGGER load_stock_added AFTER INSERT OR DELETE ON planets
    FOR EACH ROW EXECUTE FUNCTION load_ledger.site_stock('planet');
CREATE TRIGGER load_stock_changed AFTER UPDATE ON planets FOR EACH ROW
    WHEN ((OLD.metal, OLD.crystal, OLD.deuterium)
          IS DISTINCT FROM (NEW.metal, NEW.crystal, NEW.deuterium))
    EXECUTE FUNCTION load_ledger.site_stock('planet');
CREATE TRIGGER load_produced AFTER UPDATE ON planets FOR EACH ROW
    WHEN (OLD.last_resource_update IS DISTINCT FROM NEW.last_resource_update)
    EXECUTE FUNCTION load_ledger.planet_produced();
CREATE TRIGGER load_units_added AFTER INSERT OR DELETE ON planets
    FOR EACH ROW EXECUTE FUNCTION load_ledger.site_units('planet');
CREATE TRIGGER load_units_changed AFTER UPDATE ON planets FOR EACH ROW
    WHEN ((OLD.small_cargo, OLD.large_cargo, OLD.light_fighter, OLD.heavy_fighter, OLD.cruiser,
           OLD.battleship, OLD.battlecruiser, OLD.bomber, OLD.destroyer, OLD.deathstar,
           OLD.colony_ship, OLD.recycler, OLD.espionage_probe, OLD.solar_satellite,
           OLD.salvager, OLD.surveyor, OLD.excavator,
           OLD.rocket_launcher, OLD.light_laser, OLD.heavy_laser, OLD.gauss_cannon, OLD.ion_cannon,
           OLD.plasma_turret, OLD.small_shield_dome, OLD.large_shield_dome,
           OLD.anti_ballistic_missile, OLD.interplanetary_missile)
          IS DISTINCT FROM
          (NEW.small_cargo, NEW.large_cargo, NEW.light_fighter, NEW.heavy_fighter, NEW.cruiser,
           NEW.battleship, NEW.battlecruiser, NEW.bomber, NEW.destroyer, NEW.deathstar,
           NEW.colony_ship, NEW.recycler, NEW.espionage_probe, NEW.solar_satellite,
           NEW.salvager, NEW.surveyor, NEW.excavator,
           NEW.rocket_launcher, NEW.light_laser, NEW.heavy_laser, NEW.gauss_cannon, NEW.ion_cannon,
           NEW.plasma_turret, NEW.small_shield_dome, NEW.large_shield_dome,
           NEW.anti_ballistic_missile, NEW.interplanetary_missile))
    EXECUTE FUNCTION load_ledger.site_units('planet');

CREATE TRIGGER load_stock_added AFTER INSERT OR DELETE ON moons
    FOR EACH ROW EXECUTE FUNCTION load_ledger.site_stock('moon');
CREATE TRIGGER load_stock_changed AFTER UPDATE ON moons FOR EACH ROW
    WHEN ((OLD.metal, OLD.crystal, OLD.deuterium, OLD.destroyed_at)
          IS DISTINCT FROM (NEW.metal, NEW.crystal, NEW.deuterium, NEW.destroyed_at))
    EXECUTE FUNCTION load_ledger.site_stock('moon');
CREATE TRIGGER load_units_added AFTER INSERT OR DELETE ON moons
    FOR EACH ROW EXECUTE FUNCTION load_ledger.site_units('moon');
CREATE TRIGGER load_units_changed AFTER UPDATE ON moons FOR EACH ROW
    WHEN ((OLD.small_cargo, OLD.large_cargo, OLD.light_fighter, OLD.heavy_fighter, OLD.cruiser,
           OLD.battleship, OLD.battlecruiser, OLD.bomber, OLD.destroyer, OLD.deathstar,
           OLD.colony_ship, OLD.recycler, OLD.espionage_probe, OLD.solar_satellite,
           OLD.salvager, OLD.surveyor,
           OLD.rocket_launcher, OLD.light_laser, OLD.heavy_laser, OLD.gauss_cannon, OLD.ion_cannon,
           OLD.plasma_turret, OLD.small_shield_dome, OLD.large_shield_dome)
          IS DISTINCT FROM
          (NEW.small_cargo, NEW.large_cargo, NEW.light_fighter, NEW.heavy_fighter, NEW.cruiser,
           NEW.battleship, NEW.battlecruiser, NEW.bomber, NEW.destroyer, NEW.deathstar,
           NEW.colony_ship, NEW.recycler, NEW.espionage_probe, NEW.solar_satellite,
           NEW.salvager, NEW.surveyor,
           NEW.rocket_launcher, NEW.light_laser, NEW.heavy_laser, NEW.gauss_cannon, NEW.ion_cannon,
           NEW.plasma_turret, NEW.small_shield_dome, NEW.large_shield_dome))
    EXECUTE FUNCTION load_ledger.site_units('moon');

-- Fleets ---------------------------------------------------------------------

CREATE FUNCTION load_ledger.fleet_changed() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM load_ledger.note('fleet', NEW.id, NEW.cargo_metal, NEW.cargo_crystal,
                                 NEW.cargo_deuterium);
        PERFORM load_ledger.note('fuel', NEW.id, 0, 0, NEW.fuel_consumed);
        RETURN NULL;
    ELSIF TG_OP = 'DELETE' THEN
        PERFORM load_ledger.note('fleet', OLD.id, -OLD.cargo_metal, -OLD.cargo_crystal,
                                 -OLD.cargo_deuterium);
        RETURN NULL;
    END IF;
    PERFORM load_ledger.note('fleet', NEW.id, NEW.cargo_metal - OLD.cargo_metal,
        NEW.cargo_crystal - OLD.cargo_crystal, NEW.cargo_deuterium - OLD.cargo_deuterium);
    PERFORM load_ledger.note('fuel', NEW.id, 0, 0, NEW.fuel_consumed - OLD.fuel_consumed);
    IF LEAST(NEW.cargo_metal, NEW.cargo_crystal, NEW.cargo_deuterium) < 0 THEN
        INSERT INTO load_ledger.below_zero (place, id, contents)
        VALUES ('fleet', NEW.id, to_jsonb(NEW));
    END IF;
    IF NEW.result IS DISTINCT FROM OLD.result THEN
        IF NEW.result ->> 'mission' = 'expedition' AND NEW.result ->> 'outcome' = 'resources'
           AND OLD.result ->> 'outcome' IS DISTINCT FROM 'resources' THEN
            PERFORM load_ledger.note('found', NEW.id, -(NEW.result ->> 'metal')::NUMERIC,
                -(NEW.result ->> 'crystal')::NUMERIC, -(NEW.result ->> 'deuterium')::NUMERIC);
        ELSIF NEW.mission_type = 'expedition' AND OLD.status = 'returning'
              AND NEW.status = 'completed' AND NEW.result @> '{"outcome":"ships","returned":true}'
              AND OLD.result ->> 'outcome' = 'ships' THEN
            -- The salvage is credited only on the exact-once landing.
            PERFORM load_ledger.note_units('found', NEW.id, jsonb_build_object(
                OLD.result ->> 'shipType', (OLD.result ->> 'amount')::BIGINT), -1);
        ELSIF NEW.mission_type = 'expedition' AND NEW.result ->> 'outcome' IN ('black_hole','pirates','aliens')
              AND OLD.status IN ('outbound','holding') AND NEW.status IN ('destroyed','returning') THEN
            PERFORM load_ledger.note_units('lost', NEW.id, NEW.result -> 'losses', 1);
            IF NEW.status = 'destroyed' THEN
                PERFORM load_ledger.note('lost', NEW.id, OLD.cargo_metal, OLD.cargo_crystal, OLD.cargo_deuterium);
            END IF;
        ELSIF NEW.result ->> 'mission' = 'expedition' AND NEW.result ->> 'outcome' = 'damage'
              AND OLD.result ->> 'outcome' IS DISTINCT FROM 'damage' THEN
            PERFORM load_ledger.note_units('lost', NEW.id, jsonb_build_object(
                NEW.result ->> 'shipType', (NEW.result ->> 'lost')::BIGINT), 1);
        ELSIF NEW.result ->> 'outcome' = 'probes_lost'
              AND OLD.result ->> 'outcome' IS DISTINCT FROM 'probes_lost' THEN
            PERFORM load_ledger.note_units('lost', NEW.id, jsonb_build_object(
                'espionage_probe', (NEW.result ->> 'probesLost')::BIGINT), 1);
        ELSIF NEW.result ->> 'colonized' = 'true'
              AND OLD.result ->> 'colonized' IS DISTINCT FROM 'true' THEN
            PERFORM load_ledger.note_units('settled', NEW.id, '{"colony_ship": 1}', 1);
        END IF;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_fleet_added AFTER INSERT OR DELETE ON fleets
    FOR EACH ROW EXECUTE FUNCTION load_ledger.fleet_changed();
CREATE TRIGGER load_fleet_changed AFTER UPDATE ON fleets FOR EACH ROW
    WHEN ((OLD.cargo_metal, OLD.cargo_crystal, OLD.cargo_deuterium, OLD.fuel_consumed, OLD.result)
          IS DISTINCT FROM
          (NEW.cargo_metal, NEW.cargo_crystal, NEW.cargo_deuterium, NEW.fuel_consumed, NEW.result))
    EXECUTE FUNCTION load_ledger.fleet_changed();

CREATE FUNCTION load_ledger.fleet_ships() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_OP <> 'INSERT' THEN
        INSERT INTO load_ledger.units (account, place, unit, amount)
        SELECT 'fleet', OLD.fleet_id, OLD.ship_type, -OLD.current_count
        WHERE OLD.current_count <> 0;
    END IF;
    IF TG_OP <> 'DELETE' THEN
        INSERT INTO load_ledger.units (account, place, unit, amount)
        SELECT 'fleet', NEW.fleet_id, NEW.ship_type, NEW.current_count
        WHERE NEW.current_count <> 0;
        IF NEW.current_count < 0 THEN
            INSERT INTO load_ledger.below_zero (place, id, contents)
            VALUES ('fleet', NEW.fleet_id, to_jsonb(NEW));
        END IF;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_fleet_ships AFTER INSERT OR UPDATE OR DELETE ON fleet_mission_ships
    FOR EACH ROW EXECUTE FUNCTION load_ledger.fleet_ships();

-- Battles --------------------------------------------------------------------

CREATE FUNCTION load_ledger.battle() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE
    attempt JSONB := NEW.moon_destruction;
    lost BIGINT := (attempt ->> 'deathstarsLost')::BIGINT;
    survived BIGINT := (NEW.attacker_forces ->> 'deathstar')::BIGINT
                       - COALESCE((NEW.attacker_losses ->> 'deathstar')::BIGINT, 0);
BEGIN
    PERFORM load_ledger.note_units('destroyed', NEW.id, NEW.attacker_losses, 1);
    PERFORM load_ledger.note_units('destroyed', NEW.id, NEW.defender_losses, 1);
    PERFORM load_ledger.note_units('destroyed', NEW.id, NEW.defense_rebuilt, -1);
    -- A destroy mission fights alone. Only after the combat losses above
    -- are settled does the surviving fleet try to break the moon (MOO-044).
    IF NEW.target_kind = 'moon' AND NEW.winner = 'attacker'
       AND attempt @> '{"moonDestroyed":false}' AND lost BETWEEN 1 AND survived
       AND (attempt ->> 'deathstars')::BIGINT = survived
       AND EXISTS (
           SELECT 1 FROM fleets f JOIN fleet_mission_ships s ON s.fleet_id = f.id
           WHERE f.id = NEW.fleet_id AND f.universe_id = NEW.universe_id
             AND f.user_id = NEW.attacker_id AND f.mission_type = 'destroy'
             AND f.target_moon_id = NEW.target_moon_id
             AND s.ship_type = 'deathstar' AND s.current_count = survived - lost
       ) THEN
        PERFORM load_ledger.note_units('destroyed', NEW.id, jsonb_build_object('deathstar', lost), 1);
        -- Loot taken before the attempt never enters a fleet stock row if
        -- the last ship sinks. Account for exactly the reported loot, never
        -- the observed deficit or the moon's remaining stock.
        IF attempt @> '{"fleetDestroyed":true}' AND lost = survived
           AND NOT EXISTS (SELECT 1 FROM fleet_mission_ships
                           WHERE fleet_id = NEW.fleet_id AND current_count <> 0)
           AND EXISTS (
               SELECT 1 FROM load_ledger.stock
               WHERE tx = pg_current_xact_id()::TEXT::BIGINT
                 AND account = 'moon' AND place = NEW.target_moon_id
                 AND (metal, crystal, deuterium) = (-NEW.loot_metal, -NEW.loot_crystal, -NEW.loot_deuterium)
           ) THEN
            PERFORM load_ledger.note('sunk loot', NEW.id, NEW.loot_metal, NEW.loot_crystal, NEW.loot_deuterium);
        END IF;
    END IF;
    -- Debris is made of destroyed ships.
    PERFORM load_ledger.note('wreckage', NEW.id, -NEW.debris_metal, -NEW.debris_crystal, 0);
    RETURN NULL;
END $$;
CREATE TRIGGER load_battle AFTER INSERT ON combat_reports
    FOR EACH ROW EXECUTE FUNCTION load_ledger.battle();

-- The report itself has the losses of the leader and of the owner of the place.
-- What the others lost is with them.
CREATE FUNCTION load_ledger.battle_of_others() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    PERFORM load_ledger.note_units('destroyed', NEW.report_id, NEW.losses, 1);
    PERFORM load_ledger.note_units('destroyed', NEW.report_id, NEW.rebuilt, -1);
    RETURN NULL;
END $$;
CREATE TRIGGER load_battle AFTER INSERT ON combat_report_participants
    FOR EACH ROW WHEN (NEW.slot > 0) EXECUTE FUNCTION load_ledger.battle_of_others();

CREATE FUNCTION load_ledger.debris() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_OP <> 'INSERT' THEN
        PERFORM load_ledger.note('debris', OLD.id, -OLD.metal, -OLD.crystal, -OLD.deuterium);
    END IF;
    IF TG_OP <> 'DELETE' THEN
        PERFORM load_ledger.note('debris', NEW.id, NEW.metal, NEW.crystal, NEW.deuterium);
        IF LEAST(NEW.metal, NEW.crystal, NEW.deuterium) < 0 THEN
            INSERT INTO load_ledger.below_zero (place, id, contents)
            VALUES ('debris', NEW.id, to_jsonb(NEW));
        END IF;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_debris AFTER INSERT OR UPDATE OR DELETE ON debris_fields
    FOR EACH ROW EXECUTE FUNCTION load_ledger.debris();

CREATE FUNCTION load_ledger.wreck() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM load_ledger.note_units('dock', NEW.id, NEW.ships, 1);
        PERFORM load_ledger.note_units('saved', NEW.id, NEW.ships, -1);
    ELSIF OLD.claimed_at IS NULL AND NEW.claimed_at IS NOT NULL THEN
        PERFORM load_ledger.note_units('dock', NEW.id, NEW.ships, -1);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_wreck AFTER INSERT OR UPDATE ON space_dock_wrecks
    FOR EACH ROW EXECUTE FUNCTION load_ledger.wreck();

CREATE FUNCTION load_ledger.missiles() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM load_ledger.note_units('fired', NEW.id,
            jsonb_build_object('interplanetary_missile', NEW.missiles), 1);
    ELSIF NEW.status = 'resolved' AND OLD.status <> 'resolved' THEN
        PERFORM load_ledger.note_units('fired', NEW.id,
            jsonb_build_object('anti_ballistic_missile', COALESCE(NEW.intercepted, 0)), 1);
        PERFORM load_ledger.note_units('destroyed', NEW.id, NEW.destroyed, 1);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_missiles AFTER INSERT OR UPDATE ON missile_attacks
    FOR EACH ROW EXECUTE FUNCTION load_ledger.missiles();

-- Orders ---------------------------------------------------------------------

-- What an order holds: what was paid for and is not delivered.
CREATE FUNCTION load_ledger.order_holds(p_row JSONB) RETURNS BIGINT[] LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN COALESCE((p_row ->> 'paid')::BOOLEAN, TRUE)
                 AND (p_row ->> 'status' IN ('queued', 'waiting', 'processing')
                      OR p_row ->> 'refund_state' = 'owed')
           THEN load_ledger.order_share(p_row, FALSE) ELSE '{0,0,0}' END
$$;
-- The cost of the units that are delivered, or of those that are not. A part of
-- one resource that does not come out even stays with those not delivered.
CREATE FUNCTION load_ledger.order_share(p_row JSONB, p_delivered BOOLEAN) RETURNS BIGINT[]
LANGUAGE sql IMMUTABLE AS $$
    SELECT array_agg(CASE WHEN p_delivered THEN part.done ELSE part.cost - part.done END
                     ORDER BY part.place)
    FROM (
        SELECT place, cost, CASE
            WHEN p_row ? 'delivered_quantity' THEN div(cost::NUMERIC
                     * (p_row ->> 'delivered_quantity')::NUMERIC,
                     GREATEST((p_row ->> 'quantity')::NUMERIC, 1))::BIGINT
            WHEN p_row ->> 'status' = 'completed' THEN cost
            ELSE 0 END AS done
        FROM unnest(ARRAY[(p_row ->> 'metal_cost')::BIGINT, (p_row ->> 'crystal_cost')::BIGINT,
                          (p_row ->> 'deuterium_cost')::BIGINT])
             WITH ORDINALITY AS costs (cost, place)
    ) AS part
$$;

CREATE FUNCTION load_ledger.order_changed() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE
    before JSONB := CASE WHEN TG_OP <> 'INSERT' THEN to_jsonb(OLD) END;
    after JSONB := CASE WHEN TG_OP <> 'DELETE' THEN to_jsonb(NEW) END;
    held BIGINT[] := '{0,0,0}';
    holds BIGINT[] := '{0,0,0}';
    had BIGINT[] := '{0,0,0}';
    has BIGINT[] := '{0,0,0}';
    units BIGINT;
BEGIN
    IF before IS NOT NULL THEN
        held := load_ledger.order_holds(before);
        had := load_ledger.order_share(before, TRUE);
    END IF;
    IF after IS NOT NULL THEN
        holds := load_ledger.order_holds(after);
        has := load_ledger.order_share(after, TRUE);
    ELSE
        has := had;
    END IF;
    PERFORM load_ledger.note('order', COALESCE(after ->> 'id', before ->> 'id')::BIGINT,
        holds[1] - held[1], holds[2] - held[2], holds[3] - held[3]);
    PERFORM load_ledger.note('spent', COALESCE(after ->> 'id', before ->> 'id')::BIGINT,
        has[1] - had[1], has[2] - had[2], has[3] - had[3]);
    IF TG_ARGV[0] = 'units' AND after IS NOT NULL THEN
        units := (after ->> 'delivered_quantity')::BIGINT
                 - COALESCE((before ->> 'delivered_quantity')::BIGINT, 0);
        PERFORM load_ledger.note_units('built', (after ->> 'id')::BIGINT,
            jsonb_build_object(after ->> 'unit_type', units), -1);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_order AFTER INSERT OR UPDATE OR DELETE ON construction_queue
    FOR EACH ROW EXECUTE FUNCTION load_ledger.order_changed('building');
CREATE TRIGGER load_order AFTER INSERT OR UPDATE OR DELETE ON research_queue
    FOR EACH ROW EXECUTE FUNCTION load_ledger.order_changed('research');
CREATE TRIGGER load_order AFTER INSERT OR UPDATE OR DELETE ON shipyard_queue
    FOR EACH ROW EXECUTE FUNCTION load_ledger.order_changed('units');

-- Trade, treasuries, small costs ---------------------------------------------

CREATE FUNCTION load_ledger.listing_changed() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE
    sign INTEGER;
    part RECORD;
BEGIN
    IF TG_OP = 'INSERT' THEN
        sign := 1;
        part := NEW;
    ELSIF OLD.status = 'open' AND NEW.status <> 'open' THEN
        sign := -1;
        part := OLD;
        IF NEW.accepted_at IS NOT NULL THEN
            PERFORM load_ledger.note('fee', NEW.id,
                CASE WHEN NEW.offered_resource = 'metal' THEN NEW.fee_amount ELSE 0 END,
                CASE WHEN NEW.offered_resource = 'crystal' THEN NEW.fee_amount ELSE 0 END,
                CASE WHEN NEW.offered_resource = 'deuterium' THEN NEW.fee_amount ELSE 0 END);
        END IF;
    ELSE
        RETURN NULL;
    END IF;
    IF part.status = 'open' THEN
        PERFORM load_ledger.note('listing', part.id,
            sign * CASE WHEN part.offered_resource = 'metal'
                        THEN part.offered_amount + part.fee_amount ELSE 0 END,
            sign * CASE WHEN part.offered_resource = 'crystal'
                        THEN part.offered_amount + part.fee_amount ELSE 0 END,
            sign * (part.fuel_reserved + CASE WHEN part.offered_resource = 'deuterium'
                        THEN part.offered_amount + part.fee_amount ELSE 0 END));
        PERFORM load_ledger.note_units('listing', part.id, jsonb_build_object(
            'small_cargo', part.small_cargo, 'large_cargo', part.large_cargo), sign);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_listing AFTER INSERT OR UPDATE ON market_listings
    FOR EACH ROW EXECUTE FUNCTION load_ledger.listing_changed();

CREATE FUNCTION load_ledger.treasury_changed() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    PERFORM load_ledger.note('treasury', NEW.id, NEW.metal_treasury - OLD.metal_treasury,
        NEW.crystal_treasury - OLD.crystal_treasury,
        NEW.deuterium_treasury - OLD.deuterium_treasury);
    RETURN NULL;
END $$;
CREATE TRIGGER load_treasury AFTER UPDATE ON alliances
    FOR EACH ROW EXECUTE FUNCTION load_ledger.treasury_changed();

-- A withdrawal leaves the treasury with the order, and gets into the fleet when
-- it has arrived there. Between the two only the order says that it exists.
CREATE FUNCTION load_ledger.withdrawal() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF NEW.direction = 'withdrawal' THEN
        IF TG_OP = 'INSERT' THEN
            PERFORM load_ledger.note('withdrawal', NEW.id, NEW.metal, NEW.crystal, NEW.deuterium);
        ELSIF OLD.status = 'under_way' AND NEW.status <> 'under_way' THEN
            PERFORM load_ledger.note('withdrawal', NEW.id, -OLD.metal, -OLD.crystal,
                                     -OLD.deuterium);
        END IF;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_withdrawal AFTER INSERT OR UPDATE ON alliance_treasury_deliveries
    FOR EACH ROW EXECUTE FUNCTION load_ledger.withdrawal();

CREATE FUNCTION load_ledger.depot() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    PERFORM load_ledger.note('fuel', NEW.fleet_id, 0, 0, NEW.deuterium);
    RETURN NULL;
END $$;
CREATE TRIGGER load_depot AFTER INSERT ON alliance_depot_supplies
    FOR EACH ROW EXECUTE FUNCTION load_ledger.depot();

CREATE FUNCTION load_ledger.scan() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    PERFORM load_ledger.note('scan', NEW.id, 0, 0, NEW.deuterium_cost);
    RETURN NULL;
END $$;
CREATE TRIGGER load_scan AFTER INSERT ON phalanx_scans
    FOR EACH ROW EXECUTE FUNCTION load_ledger.scan();

-- Dark Matter ----------------------------------------------------------------

CREATE FUNCTION load_ledger.dark_matter_changed() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_TABLE_NAME = 'users' THEN
        INSERT INTO load_ledger.dark_matter (account, user_id, amount)
        VALUES ('player', NEW.id, NEW.dark_matter - OLD.dark_matter);
        IF NEW.dark_matter < 0 THEN
            INSERT INTO load_ledger.below_zero (place, id, contents)
            VALUES ('dark matter', NEW.id, to_jsonb(NEW.dark_matter));
        END IF;
    ELSE
        INSERT INTO load_ledger.dark_matter (account, user_id, amount)
        VALUES (NEW.kind, NEW.user_id, -NEW.amount);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER load_dark_matter AFTER UPDATE ON users FOR EACH ROW
    WHEN (OLD.dark_matter IS DISTINCT FROM NEW.dark_matter)
    EXECUTE FUNCTION load_ledger.dark_matter_changed();
CREATE TRIGGER load_dark_matter AFTER INSERT ON dark_matter_ledger
    FOR EACH ROW EXECUTE FUNCTION load_ledger.dark_matter_changed();

-- Inventory ------------------------------------------------------------------

-- What is there, counted from the places themselves. Taken before and after a
-- run: the difference has to be what the books say, so no change got past them.
CREATE FUNCTION load_ledger.inventory()
RETURNS TABLE (account TEXT, metal NUMERIC, crystal NUMERIC, deuterium NUMERIC)
LANGUAGE sql SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT 'planet', sum(metal), sum(crystal), sum(deuterium) FROM planets
    UNION ALL SELECT 'moon', sum(metal), sum(crystal), sum(deuterium) FROM moons
    UNION ALL SELECT 'fleet', sum(cargo_metal), sum(cargo_crystal), sum(cargo_deuterium)
              FROM fleets
    UNION ALL SELECT 'debris', sum(metal), sum(crystal), sum(deuterium) FROM debris_fields
    UNION ALL SELECT 'treasury', sum(metal_treasury), sum(crystal_treasury),
                     sum(deuterium_treasury) FROM alliances
    UNION ALL SELECT 'withdrawal', sum(metal), sum(crystal), sum(deuterium)
              FROM alliance_treasury_deliveries
              WHERE direction = 'withdrawal' AND status = 'under_way'
    UNION ALL SELECT 'order', sum(held[1]), sum(held[2]), sum(held[3]) FROM (
        SELECT load_ledger.order_holds(to_jsonb(o)) AS held FROM construction_queue AS o
        UNION ALL SELECT load_ledger.order_holds(to_jsonb(o)) FROM research_queue AS o
        UNION ALL SELECT load_ledger.order_holds(to_jsonb(o)) FROM shipyard_queue AS o) AS orders
    UNION ALL SELECT 'listing',
        sum(CASE WHEN offered_resource = 'metal' THEN offered_amount + fee_amount ELSE 0 END),
        sum(CASE WHEN offered_resource = 'crystal' THEN offered_amount + fee_amount ELSE 0 END),
        sum(fuel_reserved + CASE WHEN offered_resource = 'deuterium'
                                 THEN offered_amount + fee_amount ELSE 0 END)
        FROM market_listings WHERE status = 'open'
$$;

CREATE FUNCTION load_ledger.unit_inventory()
RETURNS TABLE (account TEXT, unit TEXT, amount NUMERIC)
LANGUAGE sql SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT 'planet', name.key, sum(name.value::NUMERIC)
    FROM planets, jsonb_each_text(to_jsonb(planets)) AS name
    WHERE load_ledger.is_unit(name.key) GROUP BY name.key
    UNION ALL SELECT 'moon', name.key, sum(name.value::NUMERIC)
    FROM moons, jsonb_each_text(to_jsonb(moons)) AS name
    WHERE load_ledger.is_unit(name.key) GROUP BY name.key
    UNION ALL SELECT 'fleet', ship_type, sum(current_count) FROM fleet_mission_ships
    GROUP BY ship_type
    UNION ALL SELECT 'listing', 'small_cargo', sum(small_cargo) FROM market_listings
    WHERE status = 'open'
    UNION ALL SELECT 'listing', 'large_cargo', sum(large_cargo) FROM market_listings
    WHERE status = 'open'
    UNION ALL SELECT 'dock', ship.key, sum(ship.value::NUMERIC)
    FROM space_dock_wrecks, jsonb_each_text(ships) AS ship
    WHERE claimed_at IS NULL GROUP BY ship.key
$$;

CREATE TABLE load_ledger.opening AS SELECT * FROM load_ledger.inventory();
CREATE TABLE load_ledger.opening_units AS SELECT * FROM load_ledger.unit_inventory();
