//! Missile attacks against PostgreSQL: launch, protection, impact, reports.

mod fleet_support;

use std::collections::BTreeMap;

use fleet_support::{Player, World};
use game_economy::Unit;
use game_universe::{LocalizedText, UniverseState};
use platform_db::{
    AllianceFoundInput, FleetWriteError, GameplayVacationError, MissileAttackRow,
    MissileLaunchInput, MissileProcessResult, MissileReportRow, UniverseActor, UniverseChange,
    UniverseCreateInput, UniverseMergeError,
};

const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};
const SCORE: i64 = 1_000_000;

/// Attacker and defender in one system, the attacker with twenty missiles.
async fn scene() -> World {
    let mut world = World::create().await;
    world.move_next_to_attacker(1).await;
    world
        .stock(
            world.attacker.planet_id,
            "missile_silo = 5, interplanetary_missile = 20",
        )
        .await;
    world.research(&world.attacker, "impulse_drive = 1").await;
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO player_scores (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE player_scores SET total_score = {SCORE}, military_score = {SCORE},
                    military_remainder = 0"
        ))
        .await
        .unwrap();
    world
}

fn order(world: &World, command: &str, missiles: i64) -> MissileLaunchInput {
    let (galaxy, system, position) = world.defender.coordinates;
    MissileLaunchInput {
        user_id: world.attacker.id.clone(),
        universe_id: world.universe_id,
        command_id: command.to_string(),
        origin_planet_id: world.attacker.planet_id.to_string(),
        target_galaxy: galaxy,
        target_system: system,
        target_position: position,
        missiles,
        primary_target: None,
    }
}

async fn launch(world: &World, input: MissileLaunchInput) -> Result<MissileAttackRow, String> {
    world
        .database
        .launch_missiles(input)
        .await
        .map(|launched| launched.attack)
        .map_err(|error| match error {
            FleetWriteError::Invalid(message) => message,
            other => format!("{other:?}"),
        })
}

async fn make_due(world: &World) {
    world
        .client
        .batch_execute(
            "UPDATE missile_attacks
             SET launched_at = launched_at - INTERVAL '1 day',
                 arrives_at = arrives_at - INTERVAL '1 day',
                 retry_at = CASE WHEN retry_at IS NOT NULL THEN clock_timestamp() END
             WHERE status = 'in_flight'",
        )
        .await
        .unwrap();
}

async fn tick(world: &World) -> MissileProcessResult {
    world
        .database
        .process_due_missile_attacks(100)
        .await
        .unwrap()
}

async fn impact(world: &World) {
    make_due(world).await;
    let result = tick(world).await;
    assert_eq!((result.resolved, result.failed), (1, 0), "{result:?}");
}

async fn reports(world: &World, player: &Player) -> Vec<MissileReportRow> {
    world
        .database
        .missile_reports_for_user(&player.id, world.universe_id, None, 100)
        .await
        .unwrap()
}

async fn missiles_left(world: &World) -> i64 {
    world
        .number(&format!(
            "SELECT interplanetary_missile FROM planets WHERE id = {}",
            world.attacker.planet_id
        ))
        .await
}

async fn score(world: &World, player: &Player) -> i64 {
    world
        .number(&format!(
            "SELECT total_score FROM player_scores WHERE user_id = {}",
            player.user_id
        ))
        .await
}

/// Points left after these units are gone.
fn score_without(units: &[(Unit, i64)]) -> i64 {
    let lost = units
        .iter()
        .map(|(unit, count)| {
            let cost = unit.spec().cost;
            (cost.metal + cost.crystal + cost.deuterium) * count
        })
        .sum::<i64>();
    (SCORE * 1_000 - lost) / 1_000
}

/// Everything on the defender's planet that missiles must leave alone. It is
/// settled first, because that stores its energy.
async fn untouched(world: &World) -> serde_json::Value {
    world
        .database
        .gameplay_planet_for_user(&world.defender.id, &world.defender.planet_id.to_string())
        .await
        .unwrap();
    world
        .client
        .query_one(
            "SELECT to_jsonb(planet) - ARRAY['rocket_launcher', 'light_laser', 'gauss_cannon',
                        'anti_ballistic_missile', 'last_resource_update'] AS rest
             FROM planets AS planet WHERE id = $1",
            &[&world.defender.planet_id],
        )
        .await
        .unwrap()
        .get("rest")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_launch_empties_the_silo_warns_the_target_and_counts_once() {
    let world = scene().await;
    let preview = world
        .database
        .preview_missiles(order(&world, "", 3))
        .await
        .unwrap();
    assert_eq!(
        (
            preview.distance_systems,
            preview.range_systems,
            preview.missiles_available
        ),
        (0, 4, 20)
    );
    assert_eq!(missiles_left(&world).await, 20, "a preview takes nothing");

    let attack = launch(&world, order(&world, "one", 3)).await.unwrap();
    assert_eq!(attack.missiles, 3);
    assert_eq!(
        attack.arrives_at_unix - attack.launched_at_unix,
        preview.duration_seconds
    );
    assert_eq!(missiles_left(&world).await, 17);
    // The same command again, and with another content.
    let again = world
        .database
        .launch_missiles(order(&world, "one", 3))
        .await
        .unwrap();
    assert!(again.idempotent_replay);
    assert_eq!(again.attack, attack);
    assert_eq!(
        world
            .database
            .launch_missiles(order(&world, "one", 4))
            .await,
        Err(FleetWriteError::IdempotencyConflict)
    );
    assert_eq!(missiles_left(&world).await, 17);

    let flights = world
        .database
        .missiles_in_flight(&world.attacker.id, world.universe_id)
        .await
        .unwrap();
    assert_eq!(flights, std::slice::from_ref(&attack));
    let incoming = world
        .database
        .missiles_in_flight(&world.defender.id, world.universe_id)
        .await
        .unwrap();
    assert!(incoming.is_empty());

    // FLT-021: from launch, without the number.
    let warnings = world.notices(&world.defender).await;
    let [(kind, warning)] = &warnings[..] else {
        panic!("{warnings:?}");
    };
    assert_eq!(kind, "under_attack");
    assert_eq!(warning["arrivesAt"], attack.arrives_at_unix);
    assert_eq!(warning["origin"]["position"], world.attacker.coordinates.2);
    let mut keys = warning.as_object().unwrap().keys().collect::<Vec<_>>();
    keys.sort();
    assert_eq!(keys, ["arrivesAt", "event", "origin", "target"]);

    // Not due yet, so nothing happens.
    assert_eq!(tick(&world).await, MissileProcessResult::default());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_launch_needs_silo_stock_range_and_one_galaxy() {
    let world = scene().await;
    let refused = |input: MissileLaunchInput| {
        let world = &world;
        async move { launch(world, input).await.unwrap_err() }
    };
    assert!(refused(order(&world, "a", 21)).await.contains("holds 20"));
    assert!(refused(order(&world, "b", 0))
        .await
        .contains("at least one"));
    assert!(refused(order(&world, "", 1)).await.contains("command id"));
    for wrong in ["cruiser", "interplanetary_missile", "nonsense"] {
        let mut input = order(&world, "c", 1);
        input.primary_target = Some(wrong.to_string());
        assert!(
            refused(input).await.contains("must be a defence"),
            "{wrong}"
        );
    }
    // Someone else's planet, and an empty place.
    let mut foreign = order(&world, "d", 1);
    foreign.origin_planet_id = world.outsider.planet_id.to_string();
    assert_eq!(refused(foreign).await, "NotFound");
    let mut nowhere = order(&world, "e", 1);
    nowhere.target_position = 14;
    assert_eq!(refused(nowhere).await, "NotFound");

    let place = |galaxy: i32, system: i32| {
        let world = &world;
        async move {
            let at = format!("galaxy = {galaxy}, system = {system}");
            world.stock(world.defender.planet_id, &at).await;
        }
    };
    let (galaxy, system, _) = world.attacker.coordinates;
    let far = |distance: i32, galaxy: i32| {
        let mut input = order(&world, &format!("{galaxy}-{distance}"), 1);
        input.target_system = system + distance;
        input.target_galaxy = galaxy;
        input
    };
    place(galaxy, system + 4).await;
    let attack = launch(&world, far(4, galaxy)).await.expect("at the limit");
    assert_eq!(
        attack.arrives_at_unix - attack.launched_at_unix,
        30 + 4 * 60
    );
    place(galaxy, system + 5).await;
    assert!(refused(far(5, galaxy)).await.contains("reach only 4"));
    world.setting("missiles.range_per_drive_level", "6").await;
    launch(&world, far(5, galaxy))
        .await
        .expect("a setting counts");
    let other = if galaxy == 9 { 8 } else { galaxy + 1 };
    place(other, system).await;
    assert!(refused(far(0, other)).await.contains("galaxy"));

    place(galaxy, system).await;
    world.research(&world.attacker, "impulse_drive = 0").await;
    assert!(refused(order(&world, "f", 1))
        .await
        .contains("impulse drive"));
    world.research(&world.attacker, "impulse_drive = 1").await;
    world
        .stock(world.attacker.planet_id, "missile_silo = 3")
        .await;
    assert!(refused(order(&world, "g", 1)).await.contains("level 4"));
    assert_eq!(missiles_left(&world).await, 18);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_launches_never_spend_a_missile_twice() {
    let world = scene().await;
    let attempts = (0..12)
        .map(|number| {
            let database = world.db.database();
            let input = order(&world, &format!("volley-{number}"), 3);
            tokio::spawn(async move { database.launch_missiles(input).await })
        })
        .collect::<Vec<_>>();
    let mut launched = 0;
    for attempt in attempts {
        match attempt.await.unwrap() {
            Ok(_) => launched += 1,
            Err(FleetWriteError::Invalid(message)) => assert!(message.contains("holds 2")),
            Err(other) => panic!("{other:?}"),
        }
    }
    assert_eq!(launched, 6);
    assert_eq!(missiles_left(&world).await, 2);
    // The same command many times at once is one launch.
    let repeats = (0..6)
        .map(|_| {
            let database = world.db.database();
            let input = order(&world, "same", 1);
            tokio::spawn(async move { database.launch_missiles(input).await })
        })
        .collect::<Vec<_>>();
    for repeat in repeats {
        repeat.await.unwrap().unwrap();
    }
    assert_eq!(missiles_left(&world).await, 1);
    assert_eq!(
        world
            .number("SELECT SUM(missiles)::BIGINT FROM missile_attacks")
            .await,
        19
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_impact_is_intercepted_first_and_destroys_defences_only() {
    let world = scene().await;
    world
        .stock(
            world.defender.planet_id,
            "anti_ballistic_missile = 2, rocket_launcher = 1000, light_laser = 4, gauss_cannon = 2,
             interplanetary_missile = 5, cruiser = 7, solar_satellite = 9, robotics_factory = 3",
        )
        .await;
    let before = untouched(&world).await;
    let mut input = order(&world, "one", 3);
    input.primary_target = Some("gaussCannon".to_string());
    launch(&world, input).await.unwrap();
    impact(&world).await;

    // One missile gets through. What is left of its power after the primary
    // target goes to the first kind of the table.
    let left = Unit::InterplanetaryMissile.spec().weapon - 2.0 * Unit::GaussCannon.spec().hull();
    let launchers = (left / Unit::RocketLauncher.spec().hull()) as i64;
    assert!(launchers > 0 && launchers < 1_000);
    let row = world
        .client
        .query_one(
            "SELECT anti_ballistic_missile::BIGINT AS abm, rocket_launcher::BIGINT AS launchers,
                    light_laser::BIGINT AS lasers, gauss_cannon::BIGINT AS gauss
             FROM planets WHERE id = $1",
            &[&world.defender.planet_id],
        )
        .await
        .unwrap();
    assert_eq!(
        ["abm", "launchers", "lasers", "gauss"].map(|name| row.get::<_, i64>(name)),
        [0, 1_000 - launchers, 4, 0]
    );
    assert_eq!(untouched(&world).await, before);
    assert_eq!(world.number("SELECT count(*) FROM debris_fields").await, 0);

    assert_eq!(
        score(&world, &world.attacker).await,
        score_without(&[(Unit::InterplanetaryMissile, 3)])
    );
    assert_eq!(
        score(&world, &world.defender).await,
        score_without(&[
            (Unit::AntiBallisticMissile, 2),
            (Unit::GaussCannon, 2),
            (Unit::RocketLauncher, launchers),
        ])
    );

    let [mine] = &reports(&world, &world.attacker).await[..] else {
        panic!("one report");
    };
    assert_eq!(
        (
            mine.role.as_str(),
            mine.outcome.as_str(),
            mine.opponent.as_str()
        ),
        ("attacker", "hit", "Settler")
    );
    assert_eq!((mine.missiles, mine.intercepted), (3, 2));
    assert_eq!(
        mine.destroyed,
        BTreeMap::from([
            ("gauss_cannon".to_string(), 2),
            ("rocket_launcher".to_string(), launchers)
        ])
    );
    assert_eq!(mine.primary_target.as_deref(), Some("gauss_cannon"));
    let [theirs] = &reports(&world, &world.defender).await[..] else {
        panic!("one report");
    };
    assert_eq!(
        *theirs,
        MissileReportRow {
            role: "defender".to_string(),
            opponent: "Raider".to_string(),
            primary_target: None,
            ..mine.clone()
        }
    );
    assert!(reports(&world, &world.outsider).await.is_empty());
    let id = mine.id.to_string();
    for (player, visible) in [(&world.attacker, true), (&world.outsider, false)] {
        let found = world
            .database
            .missile_report_for_user(&player.id, world.universe_id, &id)
            .await
            .unwrap();
        assert_eq!(found.is_some(), visible);
    }
    for player in [&world.attacker, &world.defender] {
        let (kind, facts) = world.notices(player).await.pop().unwrap();
        assert_eq!(kind, "combat_report");
        assert_eq!(facts["missileReportId"], mine.id);
    }
    assert!(world.notices(&world.outsider).await.is_empty());
    assert!(world
        .database
        .missiles_in_flight(&world.attacker.id, world.universe_id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enough_interceptors_stop_everything() {
    let world = scene().await;
    world
        .stock(
            world.defender.planet_id,
            "anti_ballistic_missile = 10, rocket_launcher = 50",
        )
        .await;
    launch(&world, order(&world, "one", 4)).await.unwrap();
    impact(&world).await;
    let [report] = &reports(&world, &world.defender).await[..] else {
        panic!("one report");
    };
    assert_eq!(
        (report.outcome.as_str(), report.intercepted),
        ("intercepted", 4)
    );
    assert!(report.destroyed.is_empty());
    assert_eq!(
        world
            .number(&format!(
                "SELECT anti_ballistic_missile * 1000 + rocket_launcher FROM planets WHERE id = {}",
                world.defender.planet_id
            ))
            .await,
        6_050
    );
}

/// Technology of both sides and the combat settings count, as in battles.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn technology_and_settings_change_the_damage() {
    let world = scene().await;
    let fallen = |command: &'static str| {
        let world = &world;
        async move {
            world
                .stock(world.defender.planet_id, "rocket_launcher = 100000")
                .await;
            launch(world, order(world, command, 1)).await.unwrap();
            impact(world).await;
            reports(world, &world.attacker).await[0].destroyed["rocket_launcher"]
        }
    };
    let plain = fallen("plain").await;
    world
        .research(&world.attacker, "weapons_technology = 10")
        .await;
    assert_eq!(fallen("weapons").await, plain * 2);
    world
        .research(&world.defender, "armor_technology = 10")
        .await;
    assert_eq!(fallen("armour").await, plain);
    world.setting("combat.damage_multiplier", "2").await;
    assert_eq!(fallen("setting").await, plain * 2);

    // Both the preview and an actual strike must see this universe's rules.
    world
        .client
        .execute(
            r#"UPDATE universes SET game_settings =
                '{"missiles.flight_base_seconds":"45","combat.damage_multiplier":"3"}'
               WHERE id = $1"#,
            &[&world.universe_id],
        )
        .await
        .unwrap();
    let preview = world
        .database
        .preview_missiles(order(&world, "", 1))
        .await
        .unwrap();
    assert_eq!(preview.duration_seconds, 45);
    assert_eq!(fallen("local").await, plain * 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn several_schedulers_resolve_each_impact_once() {
    let world = scene().await;
    world
        .stock(world.defender.planet_id, "anti_ballistic_missile = 7")
        .await;
    for number in 0..10 {
        launch(&world, order(&world, &format!("n{number}"), 1))
            .await
            .unwrap();
    }
    make_due(&world).await;
    let schedulers = (0..4)
        .map(|_| {
            let database = world.db.database();
            tokio::spawn(async move { database.process_due_missile_attacks(100).await.unwrap() })
        })
        .collect::<Vec<_>>();
    let mut resolved = Vec::new();
    for scheduler in schedulers {
        let result = scheduler.await.unwrap();
        assert_eq!(result.failed, 0, "{result:?}");
        resolved.extend(result.attack_ids);
    }
    resolved.sort_unstable();
    assert_eq!(resolved.len(), 10);
    resolved.dedup();
    assert_eq!(resolved.len(), 10, "none twice");
    assert_eq!(
        world
            .number("SELECT SUM(intercepted)::BIGINT FROM missile_attacks")
            .await,
        7
    );
    assert_eq!(
        score(&world, &world.attacker).await,
        score_without(&[(Unit::InterplanetaryMissile, 10)])
    );
    assert_eq!(reports(&world, &world.defender).await.len(), 10);
}

/// A resolution that breaks off leaves nothing behind, waits, does not hold up
/// others, is reported to staff once, and is completed later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_resolution_is_undone_and_tried_again() {
    let world = scene().await;
    world
        .stock(world.defender.planet_id, "rocket_launcher = 10")
        .await;
    let broken = launch(&world, order(&world, "broken", 1)).await.unwrap();
    launch(&world, order(&world, "sound", 1)).await.unwrap();
    // The last write of the resolution fails.
    world
        .client
        .batch_execute(&format!(
            "CREATE FUNCTION test_refuse() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN RAISE EXCEPTION 'sabotaged'; END $$;
             CREATE TRIGGER test_refuse BEFORE INSERT ON notifications FOR EACH ROW
             WHEN (NEW.reference_type = 'missile_attack' AND NEW.reference_id = {}
                   AND NEW.user_id = {})
             EXECUTE FUNCTION test_refuse()",
            broken.id, world.defender.user_id
        ))
        .await
        .unwrap();
    make_due(&world).await;
    let first = tick(&world).await;
    assert_eq!((first.resolved, first.failed), (1, 1), "{first:?}");
    assert!(first.errors[0].contains("sabotaged"), "{first:?}");
    let points = score(&world, &world.attacker).await;
    assert_eq!(points, score_without(&[(Unit::InterplanetaryMissile, 1)]));
    // It waits before the next attempt.
    assert_eq!(tick(&world).await, MissileProcessResult::default());
    for attempt in 2..=6 {
        make_due(&world).await;
        let result = tick(&world).await;
        assert_eq!(result.failed, 1);
        assert_eq!(result.gave_up, usize::from(attempt == 5), "{attempt}");
    }
    assert_eq!(
        world
            .number(
                "SELECT count(*) FROM admin_notifications
                 WHERE notification_type = 'missile_resolution_failed'"
            )
            .await,
        1
    );
    world
        .client
        .batch_execute("DROP TRIGGER test_refuse ON notifications")
        .await
        .unwrap();
    impact(&world).await;
    assert_eq!(
        score(&world, &world.attacker).await,
        score_without(&[(Unit::InterplanetaryMissile, 2)])
    );
    assert_eq!(reports(&world, &world.defender).await.len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rules_that_protect_from_attacks_protect_from_missiles() {
    let world = scene().await;
    let attempt = |command: &'static str| launch(&world, order(&world, command, 1));
    let account = |player: &Player, change: &str| {
        let sql = format!("UPDATE users SET {change} WHERE id = {}", player.user_id);
        let client = &world.client;
        async move { client.batch_execute(&sql).await.unwrap() }
    };
    let own = {
        let mut input = order(&world, "own", 1);
        input.target_position = world.attacker.coordinates.2;
        input
    };
    let message = launch(&world, own).await.unwrap_err();
    assert!(message.contains("self or an ally"), "{message}");

    for (player, change, undo, refusal) in [
        (
            &world.defender,
            "vacation_mode = TRUE",
            "vacation_mode = FALSE",
            "TargetProtected",
        ),
        (
            &world.defender,
            "is_banned = TRUE",
            "is_banned = FALSE",
            "TargetProtected",
        ),
        (
            &world.attacker,
            "vacation_mode = TRUE",
            "vacation_mode = FALSE",
            "VacationMode",
        ),
        (
            &world.attacker,
            "is_banned = TRUE",
            "is_banned = FALSE",
            "Restricted",
        ),
    ] {
        account(player, change).await;
        assert_eq!(attempt("no").await.unwrap_err(), refusal, "{change}");
        account(player, undo).await;
    }

    // PLN-010, in both directions.
    world
        .setting("combat.noob_protection_enabled", "true")
        .await;
    let points = |player: &Player, value: i64| {
        let sql = format!(
            "UPDATE player_scores SET total_score = {value} WHERE user_id = {}",
            player.user_id
        );
        let client = &world.client;
        async move { client.batch_execute(&sql).await.unwrap() }
    };
    points(&world.defender, 100).await;
    assert_eq!(attempt("weak").await.unwrap_err(), "TargetProtected");
    points(&world.attacker, 100).await;
    points(&world.defender, SCORE).await;
    assert_eq!(attempt("strong").await.unwrap_err(), "TargetProtected");
    points(&world.defender, 400).await;
    attempt("equal").await.expect("both are weak");
    // The attack did not end the attacker's own protection: it follows from the
    // scores alone.
    points(&world.defender, SCORE).await;
    let mut back = order(&world, "back", 1);
    back.user_id = world.defender.id.clone();
    back.origin_planet_id = world.defender.planet_id.to_string();
    back.target_position = world.attacker.coordinates.2;
    world
        .stock(
            world.defender.planet_id,
            "missile_silo = 5, interplanetary_missile = 1",
        )
        .await;
    world.research(&world.defender, "impulse_drive = 1").await;
    assert_eq!(launch(&world, back).await.unwrap_err(), "TargetProtected");
    world
        .setting("combat.noob_protection_enabled", "false")
        .await;

    // Alliances and pacts.
    let mut alliances = Vec::new();
    for (player, tag) in [(&world.attacker, "AAA"), (&world.defender, "BBB")] {
        alliances.push(
            world
                .database
                .found_alliance(
                    player.user_id,
                    &AllianceFoundInput {
                        name: format!("Alliance {tag}"),
                        tag: tag.to_string(),
                        description: String::new(),
                        planet_id: player.planet_id,
                    },
                )
                .await
                .unwrap(),
        );
    }
    attempt("strangers").await.expect("no pact yet");
    let proposal = world
        .database
        .propose_alliance_pact(world.attacker.user_id, alliances[1])
        .await
        .unwrap();
    world
        .database
        .answer_alliance_proposal(world.defender.user_id, proposal, true)
        .await
        .unwrap();
    let message = attempt("pact").await.unwrap_err();
    assert!(message.contains("self or an ally"), "{message}");
    assert_eq!(missiles_left(&world).await, 18);
}

/// What an attack launch does besides, and a missile launch does not: missiles
/// use no fleet slot, and no limit counts them. The specification has no limit
/// on attacks at one target; the one of MOO-038 is for moons, the ones of
/// SEC-009 and ESP-007 for spies.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missiles_use_no_fleet_slot_and_count_towards_no_fleet_limit() {
    let world = scene().await;
    world
        .stock(
            world.attacker.planet_id,
            "light_fighter = 5, espionage_probe = 5",
        )
        .await;
    world
        .research(&world.attacker, "computer_technology = 0")
        .await;
    for (key, value) in [
        ("fleet.max_active_per_planet", "1"),
        ("fleet.espionage_launches_per_minute", "1"),
        ("fleet.espionage_launches_per_target", "1"),
    ] {
        world.setting(key, value).await;
    }
    for number in 0..15 {
        launch(&world, order(&world, &format!("n{number}"), 1))
            .await
            .unwrap();
    }
    // Fifteen missiles later the only slot is free, and so is the spy limit.
    world
        .launch(world.mission("spy", "espionage", "planet", &[("espionage_probe", 1)]))
        .await
        .unwrap();
    let refused = world
        .launch(world.mission("full", "attack", "planet", &[("light_fighter", 1)]))
        .await;
    assert_eq!(refused.unwrap_err(), "FleetSlotsExhausted");
    launch(&world, order(&world, "last", 1)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missiles_without_a_valid_target_are_lost_without_effect() {
    for (change, outcome, told) in [
        (
            "UPDATE users SET vacation_mode = TRUE WHERE id = {user}",
            "target_protected",
            true,
        ),
        (
            "UPDATE planets SET user_id = {outsider} WHERE id = {planet}",
            "target_changed_hands",
            false,
        ),
        (
            "DELETE FROM planets WHERE id = {planet}",
            "target_gone",
            false,
        ),
    ] {
        let world = scene().await;
        world
            .stock(
                world.defender.planet_id,
                "rocket_launcher = 10, anti_ballistic_missile = 1",
            )
            .await;
        launch(&world, order(&world, "one", 2)).await.unwrap();
        let sql = change
            .replace("{user}", &world.defender.id)
            .replace("{outsider}", &world.outsider.id)
            .replace("{planet}", &world.defender.planet_id.to_string());
        world.client.batch_execute(&sql).await.unwrap();
        impact(&world).await;

        let standing = world
            .number(
                "SELECT COALESCE(SUM(rocket_launcher + anti_ballistic_missile), 0)::BIGINT
                 FROM planets",
            )
            .await;
        assert_eq!(standing, if outcome == "target_gone" { 0 } else { 11 });
        let [report] = &reports(&world, &world.attacker).await[..] else {
            panic!("{outcome}");
        };
        assert_eq!((report.outcome.as_str(), report.intercepted), (outcome, 0));
        assert!(
            reports(&world, &world.defender).await.is_empty(),
            "{outcome}"
        );
        assert!(reports(&world, &world.outsider).await.is_empty());
        assert_eq!(missiles_left(&world).await, 18, "{outcome}");
        assert_eq!(
            score(&world, &world.attacker).await,
            score_without(&[(Unit::InterplanetaryMissile, 2)])
        );
        assert_eq!(score(&world, &world.defender).await, SCORE);
        let last = world.notices(&world.defender).await.pop().unwrap();
        assert_eq!(
            last.1["event"] == "missiles_without_effect",
            told,
            "{outcome}"
        );
    }
}

/// Own missiles block a start. Incoming missiles delay it through resolution.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn own_missiles_block_vacation_and_incoming_missiles_delay_it() {
    let world = scene().await;
    let attack = launch(&world, order(&world, "one", 1)).await.unwrap();
    match world
        .database
        .gameplay_start_vacation(&world.attacker.id)
        .await
    {
        Err(GameplayVacationError::FleetsInFlight(moving)) => {
            assert_eq!(moving.len(), 1);
            assert_eq!(moving[0].fleet_id, attack.id.to_string());
            assert_eq!(moving[0].mission, "missile_attack");
            assert_eq!(moving[0].target, world.defender.coordinates);
        }
        other => panic!("{other:?}"),
    }
    make_due(&world).await;
    let pending = world
        .database
        .gameplay_start_vacation(&world.defender.id)
        .await
        .unwrap();
    assert!(!pending.active && pending.incoming_attack);
    assert_eq!(pending.pending_reason, Some("incoming_attack"));
    assert_eq!(tick(&world).await.resolved, 1);
    assert_eq!(reports(&world, &world.attacker).await[0].outcome, "hit");
    world
        .client
        .execute(
            "UPDATE users SET vacation_schedule_retry_at = NULL WHERE id = $1",
            &[&world.defender.user_id],
        )
        .await
        .unwrap();
    assert_eq!(world.database.process_due_vacations(1).await.unwrap(), 1);
    assert!(
        world
            .database
            .gameplay_vacation(&world.defender.id)
            .await
            .unwrap()
            .active
    );
    world
        .database
        .gameplay_start_vacation(&world.attacker.id)
        .await
        .expect("the missiles are gone");
}

/// UNI-006 and UNI-010.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn maintenance_holds_missiles_and_a_merge_waits_for_them() {
    let world = scene().await;
    let database = &world.database;
    let other = database
        .create_universe(
            UniverseCreateInput {
                name: "Vega".to_string(),
                speed: 1,
                registration_open: true,
                seed: Some(42),
            },
            ADMIN,
        )
        .await
        .unwrap()
        .id;
    let state = |id: i64, next: UniverseState| async move {
        let notice = LocalizedText::new();
        database
            .change_universe(id, UniverseChange::State { next, notice }, ADMIN)
            .await
            .unwrap();
    };
    state(other, UniverseState::Online).await;
    launch(&world, order(&world, "one", 1)).await.unwrap();
    for id in [world.universe_id, other] {
        state(id, UniverseState::Maintenance).await;
    }
    let refused = launch(&world, order(&world, "closed", 1)).await;
    assert!(refused
        .unwrap_err()
        .starts_with("UniverseNotOnline(Maintenance"));
    make_due(&world).await;
    assert_eq!(tick(&world).await, MissileProcessResult::default());

    // Both ways round: missiles in the source, and in the target.
    for (source, target) in [(world.universe_id, other), (other, world.universe_id)] {
        let plan = database.plan_universe_merge(source, target).await.unwrap();
        let codes = plan
            .blockers
            .iter()
            .map(|blocker| (blocker.code, blocker.count))
            .collect::<Vec<_>>();
        assert_eq!(codes, [("missiles_in_flight", 1)]);
        assert!(matches!(
            database
                .merge_universes(source, target, &plan.digest, ADMIN)
                .await,
            Err(UniverseMergeError::Blocked(_))
        ));
    }

    state(world.universe_id, UniverseState::Online).await;
    assert_eq!(tick(&world).await.resolved, 1);
    state(world.universe_id, UniverseState::Maintenance).await;
    let plan = database
        .plan_universe_merge(world.universe_id, other)
        .await
        .unwrap();
    let merged = database
        .merge_universes(world.universe_id, other, &plan.digest, ADMIN)
        .await
        .expect("merge after the impact");
    assert_eq!(merged.moved_rows["missile_attacks"], 1);
    // The report moved with its readers.
    let reports = database
        .missile_reports_for_user(&world.defender.id, other, None, 10)
        .await
        .unwrap();
    assert_eq!(reports.len(), 1);
}

/// ALL-009. The second run stands for an impact that is processed twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_impact_counts_once_in_a_war() {
    let world = scene().await;
    let mut alliances = Vec::new();
    for (player, tag) in [(&world.attacker, "AAA"), (&world.defender, "BBB")] {
        alliances.push(
            world
                .database
                .found_alliance(
                    player.user_id,
                    &AllianceFoundInput {
                        name: format!("Alliance {tag}"),
                        tag: tag.to_string(),
                        description: String::new(),
                        planet_id: player.planet_id,
                    },
                )
                .await
                .unwrap(),
        );
    }
    world
        .database
        .declare_alliance_war(world.defender.user_id, alliances[0], "")
        .await
        .unwrap();
    world
        .stock(world.defender.planet_id, "anti_ballistic_missile = 1")
        .await;
    launch(&world, order(&world, "one", 2)).await.unwrap();
    impact(&world).await;
    let value = |unit: Unit| {
        let cost = unit.spec().cost;
        cost.metal + cost.crystal + cost.deuterium
    };
    let expected = (
        1,
        value(Unit::AntiBallisticMissile),
        2 * value(Unit::InterplanetaryMissile),
    );
    for _ in 0..2 {
        let view = world
            .database
            .alliance_diplomacy(world.attacker.user_id)
            .await
            .unwrap();
        let war = &view.wars[0];
        assert_eq!(
            (war.battles, war.destroyed_by_us, war.destroyed_by_them),
            expected
        );
        assert_eq!(tick(&world).await, MissileProcessResult::default());
        world
            .client
            .batch_execute(
                "UPDATE missile_attacks SET status = 'in_flight', outcome = NULL,
                        intercepted = NULL, destroyed = NULL, resolved_at = NULL",
            )
            .await
            .unwrap();
        assert_eq!(tick(&world).await.resolved, 1);
    }
}

/// Steps 223 to 225 on a database in use, and a second time after that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_missile_steps_upgrade_a_database_in_use() {
    let world = scene().await;
    world
        .client
        .batch_execute(
            "ALTER TABLE war_battles DROP COLUMN missile_attack_id;
             ALTER TABLE messages DROP COLUMN missile_attack_id;
             DROP FUNCTION missile_report_readers;
             DROP FUNCTION missiles_have_to_wait;
             DROP TABLE missile_attacks;
             DELETE FROM config_parameters WHERE parameter_key LIKE 'missiles.%'",
        )
        .await
        .unwrap();
    for _ in 0..2 {
        for step in [
            include_str!("../../../database/sql/steps/223_missile_attacks.sql"),
            include_str!("../../../database/sql/steps/224_missile_settings.sql"),
            include_str!("../../../database/sql/steps/225_missile_reports_in_inbox.sql"),
            // Its function for missiles went with their table.
            include_str!("../../../database/sql/steps/294_order_at_one_place.sql"),
        ] {
            world.client.batch_execute(step).await.unwrap();
        }
        // An operator's value survives the second run.
        world.setting("missiles.flight_base_seconds", "45").await;
    }
    let attack = launch(&world, order(&world, "one", 1)).await.unwrap();
    assert_eq!(attack.arrives_at_unix - attack.launched_at_unix, 45);
    impact(&world).await;
}
