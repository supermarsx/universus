//! Galaxy view, universe settings and merging on the migrated schema.

use std::collections::BTreeMap;

use game_galaxy::Coordinates;
use game_universe::{LocalizedText, UniverseState};
use platform_db::{
    registration_universe, universe_flight_settings, AccountCreateInput, Database, DebrisFilter,
    FleetLaunchInput, FleetSourceKind, RegistrationUniverseError, UniverseActor, UniverseChange,
    UniverseCreateInput, UniverseFlightError, UniverseMergeError, UniverseMergePhase,
    UniverseMergePlan, UniversePlayAccess, UniverseWriteError,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;

const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};

struct Player {
    id: i32,
    planet: i32,
    at: Coordinates,
}

async fn register(database: &Database, client: &Client, universe: i64, name: &str) -> Player {
    let account = database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{}@example.test", name.to_ascii_lowercase()),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .expect("register");
    let id = account.id.parse::<i32>().unwrap();
    assert_eq!(account.universe_id, Some(universe), "wrong universe");
    // From [1:1:1] on, so that places repeat between universes.
    client
        .execute(
            "UPDATE planets AS home SET galaxy = 1, system = 1, position = (
                     SELECT MIN(place) FROM generate_series(1, 15) AS place
                     WHERE NOT EXISTS (
                         SELECT 1 FROM planets AS other
                         WHERE other.universe_id = home.universe_id AND other.galaxy = 1
                           AND other.system = 1 AND other.position = place))
                 WHERE user_id = $1",
            &[&id],
        )
        .await
        .unwrap();
    let row = client
        .query_one(
            "SELECT id, galaxy, system, position FROM planets WHERE user_id = $1",
            &[&id],
        )
        .await
        .unwrap();
    Player {
        id,
        planet: row.get(0),
        at: Coordinates::new(row.get(1), row.get(2), row.get(3)),
    }
}

async fn second_universe(database: &Database) -> i64 {
    let created = database
        .create_universe(
            UniverseCreateInput {
                name: "Vega".to_string(),
                speed: 3,
                registration_open: true,
                seed: Some(42),
            },
            ADMIN,
        )
        .await
        .expect("create universe");
    assert_eq!(created.state, UniverseState::Creating);
    assert!(!created.accepts_registrations());
    set_state(database, created.id, UniverseState::Online).await;
    created.id
}

async fn set_state(database: &Database, id: i64, next: UniverseState) {
    let notice = LocalizedText::new();
    database
        .change_universe(id, UniverseChange::State { next, notice }, ADMIN)
        .await
        .expect("change state");
}

async fn set_registration(database: &Database, id: i64, open: bool) {
    database
        .change_universe(id, UniverseChange::Registration(open), ADMIN)
        .await
        .expect("change registration");
}

/// `first` play in universe 1, `second` in a new one. Both start at [1:1:1].
async fn two_universes(
    database: &Database,
    client: &Client,
    first: &[&str],
    second: &[&str],
) -> (i64, Vec<Player>, Vec<Player>) {
    let mut one = Vec::new();
    for name in first {
        one.push(register(database, client, 1, name).await);
    }
    let other = second_universe(database).await;
    set_registration(database, 1, false).await;
    let mut two = Vec::new();
    for name in second {
        two.push(register(database, client, other, name).await);
    }
    set_registration(database, 1, true).await;
    (other, one, two)
}

fn launch(
    player: &Player,
    universe_id: i64,
    command: &str,
    target: Coordinates,
) -> FleetLaunchInput {
    FleetLaunchInput {
        user_id: player.id.to_string(),
        universe_id,
        command_id: command.to_string(),
        mission_type: "transport".to_string(),
        source_kind: FleetSourceKind::Planet,
        origin_planet_id: player.planet.to_string(),
        origin_moon_id: None,
        target_kind: "planet".to_string(),
        target_galaxy: target.galaxy,
        target_system: target.system,
        target_position: target.position,
        acs_group_id: None,
        ships: BTreeMap::from([("small_cargo".to_string(), 1)]),
        cargo_metal: 0,
        cargo_crystal: 0,
        cargo_deuterium: 0,
        speed_percent: 100,
        hold_seconds: 0,
    }
}

async fn equip(client: &Client, planet: i32) {
    client
        .execute(
            "UPDATE planets SET small_cargo = 5, light_laser = 11, metal = 90000,
                    crystal = 80000, deuterium = 70000 WHERE id = $1",
            &[&planet],
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn uni_003_players_see_only_their_own_universe() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (other, one, two) = two_universes(&database, &client, &["Ada", "Bertil"], &["Clara"]).await;
    assert_eq!(one[0].at, two[0].at, "coordinates repeat between universes");
    client
        .batch_execute(&format!(
            "INSERT INTO alliances (name, tag, founder_id) VALUES ('Northern Star', 'NS', {ada});
             UPDATE users SET alliance_id = (SELECT id FROM alliances WHERE tag = 'NS')
             WHERE id = {ada};
             UPDATE users SET vacation_mode = TRUE, vacation_started_at = now() WHERE id = {bertil};
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields,
                                destroyed_at)
             VALUES ({moonlit}, {ada}, 1, 'Luna', 8000, 1, NULL),
                    ({moonless}, {bertil}, 1, 'Gone', 7000, 1, now());
             INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES (1, 1, 1, 1, 300, 200), (1, 1, 1, 9, 50, 0), (1, 1, 1, 10, 0, 0),
                    ({other}, 1, 1, 12, 999, 999);",
            ada = one[0].id,
            bertil = one[1].id,
            moonlit = one[0].planet,
            moonless = one[1].planet,
        ))
        .await
        .unwrap();

    let slots = database.galaxy_system(1, one[1].id, 1, 1).await.unwrap();
    assert_eq!(
        slots.iter().map(|slot| slot.position).collect::<Vec<_>>(),
        [1, 2, 9],
        "empty positions and exhausted fields are not listed"
    );
    let ada = slots[0].planet.as_ref().unwrap();
    assert_eq!((ada.owner.as_str(), ada.own), ("Ada", false));
    assert_eq!(ada.alliance_tag.as_deref(), Some("NS"));
    let moon = ada.moon.as_ref().unwrap();
    assert_eq!((moon.name.as_str(), moon.diameter), ("Luna", 8000));
    assert_eq!((slots[0].debris_metal, slots[0].debris_crystal), (300, 200));
    let bertil = slots[1].planet.as_ref().unwrap();
    assert!(bertil.own && bertil.on_vacation);
    assert!(bertil.moon.is_none(), "a destroyed moon is gone");
    assert!(slots[2].planet.is_none());
    assert_eq!(slots[2].debris_metal, 50);

    let slots = database
        .galaxy_system(other, two[0].id, 1, 1)
        .await
        .unwrap();
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].planet.as_ref().unwrap().owner, "Clara");
    assert_eq!(slots[1].position, 12);

    let summary = database.galaxy_summary(1, 9).await.unwrap();
    assert_eq!(summary.len(), 9);
    assert_eq!((summary[0].planets, summary[0].players), (2, 2));
    assert_eq!((summary[1].planets, summary[1].players), (0, 0));

    let fields = database
        .debris_fields(1, DebrisFilter::default(), None, 100)
        .await
        .unwrap();
    assert_eq!(fields.len(), 2);
    let next = database
        .debris_fields(1, DebrisFilter::default(), Some((1, 1, 1)), 100)
        .await
        .unwrap();
    assert_eq!(next, fields[1..]);
    let foreign = DebrisFilter {
        id: Some(fields[0].id),
        ..DebrisFilter::default()
    };
    assert!(
        database
            .debris_fields(other, foreign, None, 1)
            .await
            .unwrap()
            .is_empty(),
        "a field of another universe does not exist"
    );
    let totals = database.debris_totals(1).await.unwrap();
    assert_eq!((totals.fields, totals.metal, totals.crystal), (2, 350, 200));
}

#[tokio::test]
async fn uni_005_registration_reads_the_switch_and_the_state() {
    let db = TestDatabase::create().await;
    let (database, mut client) = (db.database(), db.client().await);
    let other = second_universe(&database).await;
    set_registration(&database, 1, false).await;

    let transaction = client.transaction().await.unwrap();
    assert_eq!(registration_universe(&transaction, None).await, Ok(other));
    assert_eq!(
        registration_universe(&transaction, Some(other)).await,
        Ok(other)
    );
    let closed = registration_universe(&transaction, Some(1))
        .await
        .unwrap_err();
    assert_eq!(
        closed.to_string(),
        "Registration for Universus Prime is closed"
    );
    assert_eq!(
        registration_universe(&transaction, Some(999)).await,
        Err(RegistrationUniverseError::Unknown)
    );
    transaction.rollback().await.unwrap();

    set_state(&database, other, UniverseState::Maintenance).await;
    let transaction = client.transaction().await.unwrap();
    assert!(matches!(
        registration_universe(&transaction, Some(other)).await,
        Err(RegistrationUniverseError::Closed {
            state: UniverseState::Maintenance,
            ..
        })
    ));
    assert_eq!(
        registration_universe(&transaction, None).await,
        Err(RegistrationUniverseError::NoneOpen)
    );
}

#[tokio::test]
async fn uni_006_maintenance_holds_play_and_timed_events() {
    let db = TestDatabase::create().await;
    let (database, mut client) = (db.database(), db.client().await);
    let access = |id| {
        let database = database.clone();
        async move { database.universe_play_access(id).await.unwrap() }
    };
    let held = "SELECT universe_is_held(1)";
    assert_eq!(access(1).await, UniversePlayAccess::Open);
    assert_eq!(access(99).await, UniversePlayAccess::Unknown);
    assert!(!client.query_one(held, &[]).await.unwrap().get::<_, bool>(0));

    let notice = LocalizedText::from([("en-US".to_string(), "Back at noon".to_string())]);
    database
        .change_universe(
            1,
            UniverseChange::State {
                next: UniverseState::Maintenance,
                notice,
            },
            ADMIN,
        )
        .await
        .unwrap();
    assert_eq!(
        access(1).await,
        UniversePlayAccess::Maintenance {
            notice: Some(json!({"en-US": "Back at noon"}))
        }
    );
    assert!(client.query_one(held, &[]).await.unwrap().get::<_, bool>(0));
    let transaction = client.transaction().await.unwrap();
    assert_eq!(
        universe_flight_settings(&transaction, 1).await,
        Err(UniverseFlightError::NotOnline(
            UniversePlayAccess::Maintenance {
                notice: Some(json!({"en-US": "Back at noon"}))
            }
        ))
    );
    transaction.rollback().await.unwrap();

    set_state(&database, 1, UniverseState::Online).await;
    assert_eq!(access(1).await, UniversePlayAccess::Open);
    let row = database.get_universe(1).await.unwrap().unwrap();
    assert_eq!(row.maintenance_notice, None);
    assert_eq!(row.maintenance_started_at_unix, None);
}

#[tokio::test]
async fn uni_004_settings_are_checked_saved_and_recorded() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let other = second_universe(&database).await;
    let change = |id, change| {
        let database = database.clone();
        async move { database.change_universe(id, change, ADMIN).await }
    };

    for speed in [0, 1_001] {
        let refused = change(
            1,
            UniverseChange::Speed {
                speed: Some(speed),
                fleet_speed_multiplier_milli: None,
            },
        )
        .await;
        assert!(matches!(refused, Err(UniverseWriteError::Invalid(_))));
    }
    assert_eq!(
        change(99, UniverseChange::Registration(true)).await,
        Err(UniverseWriteError::NotFound)
    );
    assert!(matches!(
        change(
            other,
            UniverseChange::State {
                next: UniverseState::Creating,
                notice: LocalizedText::new()
            }
        )
        .await,
        Err(UniverseWriteError::Conflict(_))
    ));
    let duplicate = database
        .create_universe(
            UniverseCreateInput {
                name: " vega ".to_string(),
                speed: 1,
                registration_open: true,
                seed: None,
            },
            ADMIN,
        )
        .await;
    assert!(matches!(duplicate, Err(UniverseWriteError::Conflict(_))));

    assert_eq!(
        change(other, UniverseChange::Seed(77)).await.unwrap().seed,
        77
    );
    register(&database, &client, 1, "Ada").await;
    assert!(matches!(
        change(1, UniverseChange::Seed(77)).await,
        Err(UniverseWriteError::Conflict(_))
    ));
    let text = LocalizedText::from([("en-US".to_string(), "Welcome".to_string())]);
    let row = change(other, UniverseChange::Announcement(text))
        .await
        .unwrap();
    assert_eq!(row.announcement, Some(json!({"en-US": "Welcome"})));

    let history = client
        .query(
            "SELECT action, actor_user_id FROM universe_changes
             WHERE universe_id = $1 ORDER BY id",
            &[&other],
        )
        .await
        .unwrap();
    assert_eq!(
        history
            .iter()
            .map(|row| row.get::<_, &str>(0))
            .collect::<Vec<_>>(),
        ["created", "state", "seed", "announcement"]
    );
    assert!(history.iter().all(|row| row.get::<_, i32>(1) == 7));
    assert!(client
        .execute("UPDATE universe_changes SET actor_user_id = 8", &[])
        .await
        .is_err());
}

#[tokio::test]
async fn doubling_the_speed_shortens_the_next_flight_only() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let ada = register(&database, &client, 1, "Ada").await;
    let bertil = register(&database, &client, 1, "Bertil").await;
    equip(&client, ada.planet).await;
    equip(&client, bertil.planet).await;
    client
        .execute("UPDATE research SET combustion_drive = 2", &[])
        .await
        .unwrap();

    let slow = database
        .launch_fleet(launch(&ada, 1, "slow", bertil.at))
        .await
        .expect("first flight")
        .mission;
    database
        .change_universe(
            1,
            UniverseChange::Speed {
                speed: Some(2),
                fleet_speed_multiplier_milli: Some(1_500),
            },
            ADMIN,
        )
        .await
        .unwrap();
    let fast = database
        .launch_fleet(launch(&bertil, 1, "fast", ada.at))
        .await
        .expect("second flight")
        .mission;
    assert_eq!(fast.applied_universe_speed, 2);
    assert!(
        // Twice the speed of the universe, and one and a half times for fleets.
        (slow.duration_seconds / 3 - fast.duration_seconds).abs() <= 1,
        "{} then {}",
        slow.duration_seconds,
        fast.duration_seconds
    );
    let unchanged = client
        .query_one(
            "SELECT duration_seconds FROM fleets WHERE command_id = 'slow'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(unchanged.get::<_, i64>(0), slow.duration_seconds);
    let settings = universe_flight_settings(&client, 1).await.unwrap();
    assert_eq!(settings.combined_fleet_speed_milli(2_000), 3_000);
    assert_eq!(settings.combined_fleet_speed_milli(i32::MAX), 1_000_000);
    assert_eq!(settings.combined_fleet_speed_milli(0), 1);
}

/// Production is credited when a planet is next used. A speed change must not
/// apply to the time before it.
#[tokio::test]
async fn a_speed_change_does_not_reach_back() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let ada = register(&database, &client, 1, "Ada").await;
    let bertil = register(&database, &client, 1, "Bertil").await;
    client
        .batch_execute(
            "UPDATE planets SET metal = 0, metal_mine = 10, solar_plant = 15, metal_storage = 10,
                    last_resource_update = clock_timestamp() - INTERVAL '10 hours'",
        )
        .await
        .unwrap();
    let metal = |player: i32| {
        let database = database.clone();
        async move {
            database
                .gameplay_planets_for_user(&player.to_string())
                .await
                .unwrap()[0]
                .metal
        }
    };
    let expected = metal(bertil.id).await;
    assert!(expected > 1_000, "{expected}");
    database
        .change_universe(
            1,
            UniverseChange::Speed {
                speed: Some(1_000),
                fleet_speed_multiplier_milli: None,
            },
            ADMIN,
        )
        .await
        .unwrap();
    let credited = metal(ada.id).await;
    assert!(
        (credited - expected).abs() <= 5,
        "{credited}, not {expected}"
    );
}

#[tokio::test]
async fn uni_007_statistics_are_the_counts_in_the_database() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (other, one, _) = two_universes(&database, &client, &["Ada", "Bertil"], &["Clara"]).await;
    equip(&client, one[0].planet).await;
    client
        .execute(
            "UPDATE research SET combustion_drive = 2 WHERE user_id = $1",
            &[&one[0].id],
        )
        .await
        .unwrap();
    database
        .update_account_last_login(&one[0].id.to_string())
        .await
        .unwrap();
    database
        .launch_fleet(launch(&one[0], 1, "one", one[1].at))
        .await
        .unwrap();
    let stats = database.universe_stats(1).await.unwrap();
    assert_eq!(
        (
            stats.players,
            stats.active_players,
            stats.occupied_planets,
            stats.fleets_in_flight
        ),
        (2, 1, 2, 1)
    );
    let stats = database.universe_stats(other).await.unwrap();
    assert_eq!((stats.players, stats.fleets_in_flight), (1, 0));
    let listed = database.list_universes().await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|row| row.player_count)
            .collect::<Vec<_>>(),
        [2, 1]
    );
}

// ---------------------------------------------------------------------------
// Merging
// ---------------------------------------------------------------------------

async fn plan(database: &Database, source: i64, target: i64) -> UniverseMergePlan {
    database
        .plan_universe_merge(source, target)
        .await
        .expect("merge plan")
}

fn blocker_codes(plan: &UniverseMergePlan) -> Vec<&'static str> {
    plan.blockers.iter().map(|blocker| blocker.code).collect()
}

/// Every row of every table, except what a sign-in or a plan may touch.
async fn whole_database(client: &Client) -> String {
    let tables = client
        .query(
            "SELECT format('%I', tablename) FROM pg_tables WHERE schemaname = 'public' ORDER BY 1",
            &[],
        )
        .await
        .unwrap();
    let mut all = String::new();
    for table in tables {
        let table = table.get::<_, String>(0);
        // The record of what was tried stays.
        if table == "universe_merges" {
            continue;
        }
        let digest = client
            .query_one(
                &format!(
                    "SELECT COALESCE(md5(string_agg(row::TEXT, '' ORDER BY row::TEXT)), '')
                     FROM {table} AS row"
                ),
                &[],
            )
            .await
            .unwrap()
            .get::<_, String>(0);
        all.push_str(&format!("{table} {digest}\n"));
    }
    all
}

/// Definitions a merge changes while it runs and has to restore.
async fn guards(client: &Client) -> Vec<String> {
    client
        .query(
            "SELECT format('%s %s %s', tgrelid::REGCLASS, tgname, tgenabled) FROM pg_trigger
             WHERE NOT tgisinternal
             UNION ALL
             SELECT format('%s %s %s %s %s', conrelid::REGCLASS, conname, condeferrable,
                           condeferred, convalidated)
             FROM pg_constraint WHERE contype = 'f'
             ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

async fn total(client: &Client, expression: &str) -> i64 {
    client
        .query_one(
            &format!(
                "SELECT ((SELECT COALESCE(SUM({expression}), 0) FROM planets)
                       + (SELECT COALESCE(SUM({expression}), 0) FROM moons))::BIGINT"
            ),
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

async fn debris_total(client: &Client) -> i64 {
    client
        .query_one(
            "SELECT COALESCE(SUM(metal + crystal + deuterium), 0)::BIGINT FROM debris_fields",
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

/// History with rows that forbid changes and refer to each other.
async fn add_history(client: &Client, universe: i64, player: &Player, enemy: &Player) {
    let moon = client
        .query_one(
            "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields,
                                metal, small_cargo, rocket_launcher)
             VALUES ($1, $2, $3, 'Luna', 8000, 1, 1234, 6, 3) RETURNING id",
            &[&player.planet, &player.id, &universe],
        )
        .await
        .unwrap()
        .get::<_, i32>(0);
    client
        .batch_execute(&format!(
            "INSERT INTO combat_reports (attacker_id, defender_id, planet_galaxy, planet_system,
                 planet_position, rounds, winner, attacker_losses, defender_losses, universe_id,
                 target_kind, target_planet_id, target_moon_id)
             VALUES ({enemy}, {player}, 1, 1, 1, '[]', 'draw', '{{}}', '{{}}', {universe},
                     'moon', {planet}, {moon});
             INSERT INTO gdpr_requests (user_id, universe_id, request_type, idempotency_key)
             VALUES ({player}, {universe}, 'export', 'history-{player}');
             INSERT INTO privacy_consents (universe_id, user_id, purpose, channel, status,
                 lawful_basis, policy_version, version)
             SELECT {universe}, {player}, purpose, channel, status, lawful_basis, policy_version, 1
             FROM (VALUES ('analytics', 'in_app', 'withdrawn', 'consent', 'v1'))
                 AS consent (purpose, channel, status, lawful_basis, policy_version);",
            enemy = enemy.id,
            player = player.id,
            planet = player.planet,
        ))
        .await
        .expect("history");
}

#[tokio::test]
async fn uni_009_a_merge_keeps_everything_and_moves_colliding_planets() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, one, two) = two_universes(
        &database,
        &client,
        &["Ada", "Bertil", "Cecil"],
        &["Dora", "Emil"],
    )
    .await;
    for player in one.iter().chain(&two) {
        equip(&client, player.planet).await;
    }
    add_history(&client, source, &two[0], &two[1]).await;
    add_history(&client, 1, &one[0], &one[1]).await;
    client
        .batch_execute(&format!(
            "INSERT INTO privacy_retention_settings
                 (universe_id, evidence_retention_months, changed_by_admin_id, reason_code)
             VALUES (1, 9, {ada}, 'test'), ({source}, 24, {emil}, 'test');
             INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES (1, 1, 1, 1, 300, 200), ({source}, 1, 1, 1, 30, 20), ({source}, 4, 5, 6, 7, 8);
             INSERT INTO alliances (name, tag, founder_id) VALUES ('Northern Star', 'NS', {ada});",
            ada = one[0].id,
            emil = two[1].id,
        ))
        .await
        .unwrap();
    // Names that differ only in case collide, where the schema allows them.
    let same_name = client
        .execute(
            "INSERT INTO alliances (name, tag, founder_id) VALUES ('NORTHERN STAR', 'ns', $1)",
            &[&two[0].id],
        )
        .await
        .is_ok();
    // Dora also has a planet that nobody else claims.
    client
        .execute(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             VALUES ($1, $2, 'Outpost', 3, 33, 3)",
            &[&two[0].id, &source],
        )
        .await
        .unwrap();
    for id in [1, source] {
        set_state(&database, id, UniverseState::Maintenance).await;
    }

    // The dry run lists the effects and changes nothing.
    let before = whole_database(&client).await;
    let plan = plan(&database, source, 1).await;
    assert_eq!(whole_database(&client).await, before);
    assert_eq!(blocker_codes(&plan), [""; 0]);
    assert_eq!(
        (plan.players_moving, plan.planets_moving, plan.moons_moving),
        (2, 3, 1)
    );
    assert_eq!(
        plan.relocations
            .iter()
            .map(|planet| (planet.owner_name.as_str(), planet.from, planet.to))
            .collect::<Vec<_>>(),
        [
            // [1:1:1] to [1:1:3] are taken, so 4 is nearest, then 5.
            ("Dora", two[0].at, Coordinates::new(1, 1, 4)),
            ("Emil", two[1].at, Coordinates::new(1, 1, 5)),
        ]
    );
    assert_eq!(plan.debris_merges.len(), 1);
    assert_eq!(plan.player_name_collisions, Vec::<String>::new());
    if same_name {
        let change = &plan.alliance_changes[0];
        assert_eq!(
            (change.new_name.as_str(), change.new_tag.as_str()),
            ("NORTHERN STAR 2", "ns2")
        );
    } else {
        assert!(plan.alliance_changes.is_empty());
    }

    let sums = [
        "metal",
        "crystal",
        "deuterium",
        "small_cargo",
        "light_laser",
    ];
    let mut held = Vec::new();
    for column in sums {
        held.push(total(&client, column).await);
    }
    let debris = debris_total(&client).await;
    let guarded = guards(&client).await;

    let wrong = database.merge_universes(source, 1, "0000", ADMIN).await;
    assert!(matches!(wrong, Err(UniverseMergeError::PlanChanged(_))));
    assert_eq!(
        whole_database(&client).await,
        before,
        "a refusal changes nothing"
    );

    let result = database
        .merge_universes(source, 1, &plan.digest, ADMIN)
        .await
        .expect("merge");
    assert_eq!(guards(&client).await, guarded, "triggers and keys are back");
    for (column, held) in sums.into_iter().zip(held) {
        assert_eq!(total(&client, column).await, held, "{column}");
    }
    assert_eq!(debris_total(&client).await, debris);
    assert_eq!(result.totals["planets.count"], "6");
    assert_eq!(result.totals["moons.count"], "2");
    assert_eq!(result.moved_rows["users"], 2);
    assert_eq!(result.moved_rows["combat_reports"], 1);
    assert_eq!(result.moved_rows["gdpr_requests"], 1);

    let stats = database.universe_stats(1).await.unwrap();
    assert_eq!((stats.players, stats.occupied_planets), (5, 6));
    assert_eq!(database.universe_stats(source).await.unwrap().players, 0);
    let slots = database.galaxy_system(1, two[0].id, 1, 1).await.unwrap();
    assert_eq!(
        slots
            .iter()
            .map(|slot| slot.planet.as_ref().unwrap().owner.as_str())
            .collect::<Vec<_>>(),
        ["Ada", "Bertil", "Cecil", "Dora", "Emil"]
    );
    assert!(
        slots[3].planet.as_ref().unwrap().moon.is_some(),
        "the moon came along"
    );
    assert_eq!((slots[0].debris_metal, slots[0].debris_crystal), (330, 220));

    let months = "SELECT privacy_evidence_retention_months(1)";
    assert_eq!(
        client
            .query_one(months, &[])
            .await
            .unwrap()
            .get::<_, i32>(0),
        9,
        "the setting of the receiving universe stays"
    );
    let closed = database.get_universe(source).await.unwrap().unwrap();
    assert_eq!(closed.state, UniverseState::Closed);
    assert_eq!(closed.merged_into, Some(1));
    assert!(matches!(
        database
            .change_universe(source, UniverseChange::Registration(true), ADMIN)
            .await,
        Err(UniverseWriteError::Conflict(_))
    ));

    for (player, notices) in [
        (&two[0], 1 + i64::from(same_name)),
        (&two[1], 1),
        (&one[0], 0),
    ] {
        let found = client
            .query_one(
                "SELECT COUNT(*) FROM notifications AS entry
                 JOIN notification_types AS kind ON kind.id = entry.notification_type_id
                 WHERE entry.user_id = $1 AND kind.type_name = 'universe_merged'",
                &[&player.id],
            )
            .await
            .unwrap();
        assert_eq!(found.get::<_, i64>(0), notices);
    }

    let again = database
        .merge_universes(source, 1, &plan.digest, ADMIN)
        .await;
    let Err(UniverseMergeError::Blocked(again)) = again else {
        panic!("a dissolved universe merged again: {again:?}");
    };
    assert_eq!(blocker_codes(&again), ["source_not_in_maintenance"]);

    // Play goes on in the new universe.
    set_state(&database, 1, UniverseState::Online).await;
    client
        .execute(
            "UPDATE research SET combustion_drive = 2 WHERE user_id = $1",
            &[&two[0].id],
        )
        .await
        .unwrap();
    database
        .launch_fleet(launch(&two[0], 1, "after", one[0].at))
        .await
        .expect("a moved player flies to a new neighbour");
}

/// Each planet earned at the speed of its own universe until the merge. The
/// rates and bonuses of the dissolved universe do not come along.
#[tokio::test]
async fn a_merge_of_two_speeds_credits_each_planet_at_its_own() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, one, two) = two_universes(&database, &client, &["Ada"], &["Dora"]).await;
    // Universe 1 runs at speed 1. The other one ran at 3 until five hours ago,
    // and at 6 since. Mines give nothing, so a planet earns 30 metal an hour.
    client
        .batch_execute(&format!(
            "UPDATE universes SET speed = 1 WHERE id = 1;
             UPDATE universes SET speed = 6 WHERE id = {source};
             DELETE FROM production_rate_changes WHERE universe_id = 1;
             UPDATE production_rate_changes
             SET changed_at = clock_timestamp() - INTERVAL '5 hours';
             INSERT INTO gameplay_modifiers (universe_id, effect, bonus_percent, source, starts_at)
             VALUES ({source}, 'building_time', 100, 'event', now() - INTERVAL '1 day');
             UPDATE planets SET metal = 0, metal_mine = 0,
                    last_resource_update = clock_timestamp() - INTERVAL '10 hours'",
        ))
        .await
        .unwrap();
    for id in [1, source] {
        set_state(&database, id, UniverseState::Maintenance).await;
    }
    let plan = plan(&database, source, 1).await;
    database
        .merge_universes(source, 1, &plan.digest, ADMIN)
        .await
        .expect("merge");
    let metal = |player: i32| {
        let database = database.clone();
        async move {
            database
                .gameplay_planets_for_user(&player.to_string())
                .await
                .unwrap()[0]
                .metal
        }
    };
    let (moved, stayed) = (metal(two[0].id).await, metal(one[0].id).await);
    assert!(
        (1_350..=1_352).contains(&moved),
        "5 h at 90, 5 h at 180: {moved}"
    );
    assert!((300..=301).contains(&stayed), "10 h at 30: {stayed}");
    for table in ["production_rate_changes", "gameplay_modifiers"] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE universe_id = 1");
        let taken = client.query_one(&sql, &[]).await.unwrap().get::<_, i64>(0);
        assert_eq!(taken, 0, "{table} of the dissolved universe apply here");
    }
    // From the merge on the moved planet earns at the speed of its new universe.
    client
        .execute(
            "UPDATE universe_merges SET switched_at = switched_at - INTERVAL '3 hours'",
            &[],
        )
        .await
        .unwrap();
    client
        .execute(
            "UPDATE planets SET metal = 0,
                    last_resource_update = clock_timestamp() - INTERVAL '2 hours' WHERE id = $1",
            &[&two[0].planet],
        )
        .await
        .unwrap();
    let after = metal(two[0].id).await;
    assert!((60..=61).contains(&after), "2 h at 30: {after}");
}

#[tokio::test]
async fn uni_010_a_merge_waits_for_maintenance_fleets_and_trades() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, one, two) =
        two_universes(&database, &client, &["Ada", "Bertil"], &["Clara"]).await;
    equip(&client, one[0].planet).await;
    client
        .execute(
            "UPDATE research SET combustion_drive = 2 WHERE user_id = $1",
            &[&one[0].id],
        )
        .await
        .unwrap();
    database
        .launch_fleet(launch(&one[0], 1, "flying", one[1].at))
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO trade_offers (seller_id, offer_type, resource_offered, amount_offered,
                                       resource_wanted, amount_wanted)
             VALUES ($1, 'sell', 'metal', 5, 'crystal', 5)",
            &[&two[0].id],
        )
        .await
        .unwrap();
    let blocked = plan(&database, source, 1).await;
    assert_eq!(
        blocker_codes(&blocked),
        [
            "source_not_in_maintenance",
            "target_not_in_maintenance",
            "fleets_in_flight",
            "trades_open"
        ]
    );
    for id in [1, source] {
        set_state(&database, id, UniverseState::Maintenance).await;
    }
    let before = whole_database(&client).await;
    let refused = database
        .merge_universes(source, 1, &blocked.digest, ADMIN)
        .await;
    let Err(UniverseMergeError::Blocked(refused)) = refused else {
        panic!("merged with a fleet in flight: {refused:?}");
    };
    assert_eq!(blocker_codes(&refused), ["fleets_in_flight", "trades_open"]);
    assert_eq!(whole_database(&client).await, before);

    assert_eq!(
        database.plan_universe_merge(1, 1).await,
        Err(UniverseMergeError::SameUniverse)
    );
    assert_eq!(
        database.plan_universe_merge(1, 99).await,
        Err(UniverseMergeError::NotFound)
    );
}

/// A table of a later version that cannot take the rows stops the merge, and
/// the part already done is undone.
#[tokio::test]
async fn a_merge_that_fails_half_way_leaves_nothing_behind() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, _, _) = two_universes(&database, &client, &["Ada"], &["Clara"]).await;
    for id in [1, source] {
        set_state(&database, id, UniverseState::Maintenance).await;
    }
    client
        .batch_execute(&format!(
            "CREATE TABLE zz_later (universe_id BIGINT PRIMARY KEY);
             INSERT INTO zz_later VALUES (1), ({source});"
        ))
        .await
        .unwrap();
    let plan = plan(&database, source, 1).await;
    // Production is credited first, and that may stay done.
    client
        .batch_execute("UPDATE planets SET last_resource_update = now() + INTERVAL '1 hour'")
        .await
        .unwrap();
    let before = whole_database(&client).await;
    let guarded = guards(&client).await;
    let failed = database
        .merge_universes(source, 1, &plan.digest, ADMIN)
        .await;
    assert!(
        matches!(&failed, Err(UniverseMergeError::Database(error)) if error.contains("zz_later")),
        "{failed:?}"
    );
    let known = database
        .universe_merge_progress(source)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(known.phase, UniverseMergePhase::Cancelled);
    assert!(known.cancel_reason.unwrap().contains("zz_later"));
    assert_eq!(whole_database(&client).await, before);
    assert_eq!(guards(&client).await, guarded);
}

/// The services connect as a role that owns no table.
#[tokio::test]
async fn a_role_that_owns_nothing_can_merge_but_not_move_rows_itself() {
    let db = TestDatabase::create().await;
    let (owner, client) = (db.database(), db.client().await);
    let (source, _, two) = two_universes(&owner, &client, &["Ada"], &["Clara"]).await;
    let role = format!("merger_{}", db.name());
    let role = &role[..role.len().min(63)];
    client
        .batch_execute(&format!(
            "CREATE ROLE {role} LOGIN PASSWORD 'service';
             REVOKE CREATE ON SCHEMA public FROM PUBLIC;
             GRANT USAGE ON SCHEMA public TO {role};
             GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO {role};
             GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO {role};"
        ))
        .await
        .unwrap();
    let url = db.connection_url();
    let (_, address) = url.rsplit_once('@').unwrap();
    let database =
        Database::from_database_url(&format!("postgres://{role}:service@{address}")).unwrap();
    for id in [1, source] {
        set_state(&database, id, UniverseState::Maintenance).await;
    }
    for alone in [
        "SELECT universe_merge_switch(1)",
        "SELECT universe_merge_move_history(1, 10)",
    ] {
        let refused = client.query_one(alone, &[]).await.unwrap_err();
        assert_eq!(refused.code().map(|code| code.code()), Some("55000"));
    }

    let plan = plan(&database, source, 1).await;
    let result = database
        .merge_universes(source, 1, &plan.digest, ADMIN)
        .await
        .expect("merge as the service role");
    assert_eq!(result.moved_rows["planets"], 1);
    let universe = client
        .query_one("SELECT universe_id FROM users WHERE id = $1", &[&two[0].id])
        .await
        .unwrap();
    assert_eq!(universe.get::<_, i64>(0), 1);
    let record: Value = client
        .query_one("SELECT plan FROM universe_merges", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(record["digest"], json!(plan.digest));
    drop(database);
    client
        .batch_execute(&format!("DROP OWNED BY {role}; DROP ROLE {role};"))
        .await
        .unwrap();
}

/// Two admins press the button together.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_happens_once() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, _, _) = two_universes(&database, &client, &["Ada"], &["Clara"]).await;
    for id in [1, source] {
        set_state(&database, id, UniverseState::Maintenance).await;
    }
    let plan = plan(&database, source, 1).await;
    let (first, second) = tokio::join!(
        database.merge_universes(source, 1, &plan.digest, ADMIN),
        database.merge_universes(source, 1, &plan.digest, ADMIN),
    );
    assert_eq!(
        u8::from(first.is_ok()) + u8::from(second.is_ok()),
        1,
        "{first:?} {second:?}"
    );
    assert_eq!(
        database.universe_stats(1).await.unwrap().occupied_planets,
        2
    );
}

/// What is left of a colony that was given up moves with its former owner.
#[tokio::test]
async fn a_merge_takes_the_history_of_abandoned_colonies_along() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, _, two) = two_universes(&database, &client, &["Ada"], &["Dora"]).await;
    let dora = &two[0];
    let colony = client
        .query_one(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             VALUES ($1, $2, 'Colony', 2, 2, 9) RETURNING id",
            &[&dora.id, &source],
        )
        .await
        .unwrap()
        .get::<_, i32>("id");
    client
        .batch_execute("UPDATE planets SET small_cargo = 5, deuterium = 1000000")
        .await
        .unwrap();
    let place = Coordinates {
        position: 9,
        galaxy: 2,
        system: 2,
    };
    database
        .launch_fleet(launch(dora, source, "supply", place))
        .await
        .unwrap();
    for _ in 0..2 {
        client
            .batch_execute("UPDATE fleets SET phase_due_at = departed_at")
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let result = database
            .process_due_fleet_missions("merge-test", 10, 30)
            .await
            .unwrap();
        assert_eq!(result.errors, Vec::<String>::new());
    }
    database
        .abandon_colony(&dora.id.to_string(), &colony.to_string())
        .await
        .unwrap();
    for id in [1, source] {
        set_state(&database, id, UniverseState::Maintenance).await;
    }
    let plan = plan(&database, source, 1).await;
    database
        .merge_universes(source, 1, &plan.digest, ADMIN)
        .await
        .expect("merge");
    let row = client
        .query_one(
            "SELECT f.universe_id AS fleet, f.target_abandoned, f.target_position, a.universe_id
             FROM fleets f, planet_abandonments a WHERE a.planet_id = $1",
            &[&colony],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, i64>("fleet"), 1);
    assert!(row.get::<_, bool>("target_abandoned"));
    assert_eq!(row.get::<_, i32>("target_position"), 9);
    assert_eq!(row.get::<_, i64>("universe_id"), 1);
}
