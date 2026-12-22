//! The clock of the database server can step back by a few milliseconds. What was
//! found due must then not be left, or judged differently, because a later look
//! in the same attempt reads an earlier time.

mod fleet_support;

use fleet_support::World;
use platform_testkit::TestDatabase;

/// From now on the clock of new connections is ten seconds behind in every
/// statement for which `behind` holds, written in SQL. All due times in these
/// tests are one second ago, so only such a statement takes them for the future.
async fn step_back(db: &TestDatabase, behind: &str) {
    db.client()
        .await
        .batch_execute(&format!(
            "CREATE SCHEMA stepping;
             CREATE FUNCTION stepping.behind() RETURNS INTERVAL LANGUAGE sql VOLATILE AS $$
                 SELECT CASE WHEN {behind} THEN INTERVAL '10 seconds' ELSE INTERVAL '0' END $$;
             CREATE FUNCTION stepping.now() RETURNS TIMESTAMPTZ LANGUAGE sql VOLATILE AS $$
                 SELECT pg_catalog.now() - stepping.behind() $$;
             CREATE FUNCTION stepping.clock_timestamp() RETURNS TIMESTAMPTZ
             LANGUAGE sql VOLATILE AS $$
                 SELECT pg_catalog.clock_timestamp() - stepping.behind() $$;
             GRANT USAGE ON SCHEMA stepping TO PUBLIC;
             DO $$ BEGIN EXECUTE format(
                 'ALTER DATABASE %I SET search_path = stepping, pg_catalog, public',
                 current_database()); END $$;"
        ))
        .await
        .unwrap();
}

/// The second look, which locks the row or follows on a lock. The list of what is
/// due is read before that, without one.
const UNDER_A_LOCK: &str = "pg_catalog.current_query() LIKE '%FOR UPDATE%'
    OR pg_catalog.pg_current_xact_id_if_assigned() IS NOT NULL";

async fn text(world: &World, sql: &str) -> String {
    world.client.query_one(sql, &[]).await.unwrap().get(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn due_orders_of_all_queues_are_done_in_the_pass_that_finds_them() {
    let world = World::create().await;
    let (planet, player) = (world.attacker.planet_id, world.attacker.user_id);
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO construction_queue (planet_id, building_type, level, start_time, end_time,
                 metal_cost, crystal_cost, deuterium_cost, energy_required, status, paid,
                 location_type)
             VALUES ({planet}, 'metal_mine', 1, now() - INTERVAL '1 minute',
                 now() - INTERVAL '1 second', 60, 15, 0, 0, 'queued', TRUE, 'planet');
             INSERT INTO research_queue (user_id, planet_id, research_type, level, start_time,
                 end_time, metal_cost, crystal_cost, deuterium_cost, energy_required, status)
             VALUES ({player}, {planet}, 'energy_technology', 1, now() - INTERVAL '1 minute',
                 now() - INTERVAL '1 second', 0, 800, 400, 0, 'queued');
             INSERT INTO shipyard_queue (planet_id, unit_type, quantity, start_time, end_time,
                 next_unit_at, metal_cost, crystal_cost, deuterium_cost, energy_required, status,
                 location_type)
             VALUES ({planet}, 'light_fighter', 1, now() - INTERVAL '1 minute',
                 now() - INTERVAL '1 second', now() - INTERVAL '1 second', 3000, 1000, 0, 0,
                 'queued', 'planet')"
        ))
        .await
        .unwrap();
    step_back(&world.db, UNDER_A_LOCK).await;
    let done = world
        .db
        .database()
        .process_due_gameplay_queues(10)
        .await
        .unwrap();
    assert_eq!(
        (done.buildings, done.research, done.ships, done.failed),
        (1, 1, 1, 0)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missile_that_is_due_hits_in_the_same_tick() {
    let mut world = World::create().await;
    world.move_next_to_attacker(1).await;
    world
        .stock(
            world.attacker.planet_id,
            "missile_silo = 5, interplanetary_missile = 20",
        )
        .await;
    world.research(&world.attacker, "impulse_drive = 1").await;
    let (target_galaxy, target_system, target_position) = world.defender.coordinates;
    world
        .database
        .launch_missiles(platform_db::MissileLaunchInput {
            user_id: world.attacker.id.clone(),
            universe_id: world.universe_id,
            command_id: "one".to_string(),
            origin_planet_id: world.attacker.planet_id.to_string(),
            target_galaxy,
            target_system,
            target_position,
            missiles: 1,
            primary_target: None,
        })
        .await
        .unwrap();
    world
        .client
        .batch_execute(
            "UPDATE missile_attacks SET launched_at = now() - INTERVAL '1 hour',
                    arrives_at = now() - INTERVAL '1 second'",
        )
        .await
        .unwrap();
    step_back(&world.db, UNDER_A_LOCK).await;
    let done = world
        .db
        .database()
        .process_due_missile_attacks(10)
        .await
        .unwrap();
    assert_eq!(
        (done.resolved, done.skipped, done.failed),
        (1, 0, 0),
        "{done:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wars_and_bans_that_are_over_end_in_the_same_run() {
    let world = World::create().await;
    let (one, two) = (world.attacker.user_id, world.defender.user_id);
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO alliances (id, name, tag, founder_id)
             VALUES (1, 'North', 'NRTH', {one}), (2, 'South', 'STH', {two});
             INSERT INTO alliance_members (alliance_id, user_id) VALUES (1, {one}), (2, {two})
             ON CONFLICT DO NOTHING;
             INSERT INTO alliance_wars (attacker_alliance_id, defender_alliance_id, status,
                                        started_at, ends_at)
             VALUES (1, 2, 'active', now() - INTERVAL '3 days', now() - INTERVAL '1 second');
             UPDATE users SET is_banned = TRUE WHERE id = {two};
             INSERT INTO account_suspensions (user_id, reason, suspended_by, suspended_at,
                                              expires_at)
             VALUES ({two}, 'test', {one}, now() - INTERVAL '1 day',
                     now() - INTERVAL '1 second')"
        ))
        .await
        .unwrap();
    step_back(&world.db, UNDER_A_LOCK).await;
    let database = world.db.database();
    assert_eq!(database.end_due_alliance_wars().await, Ok(1));
    assert_eq!(database.end_expired_bans(10).await.unwrap(), 1);
}

/// The listing is found and read in one transaction, with two looks at the clock.
#[tokio::test(flavor = "multi_thread")]
async fn a_listing_whose_time_is_over_is_not_called_cancelled() {
    let world = World::create().await;
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO market_listings (universe_id, seller_id, planet_id, command_id,
                 offered_resource, offered_amount, wanted_resource, wanted_amount, fee_amount,
                 fuel_reserved, small_cargo, large_cargo, status, created_at, expires_at,
                 price_milli)
             VALUES ({}, {}, {}, 'one', 'metal', 100, 'crystal', 50, 0, 1, 1, 0, 'open',
                 now() - INTERVAL '1 day', now() - INTERVAL '1 second', 1000)",
            world.universe_id, world.attacker.user_id, world.attacker.planet_id
        ))
        .await
        .unwrap();
    step_back(
        &world.db,
        "pg_catalog.current_query() LIKE '%FOR NO KEY UPDATE%'",
    )
    .await;
    let sweep = world.db.database().end_due_market_listings().await.unwrap();
    assert_eq!(sweep.errors, Vec::<String>::new());
    assert_eq!(
        text(
            &world,
            "SELECT status || ' ' || end_reason FROM market_listings"
        )
        .await,
        "expired time"
    );
}
