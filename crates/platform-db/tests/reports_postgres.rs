//! Who can read battle and espionage reports, and what they show.

mod fleet_support;

use fleet_support::World;
use platform_db::{ReportSharing, ShareOutcome};
use platform_testkit::TestDatabase;
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_sides_read_a_battle_and_nobody_else() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "battleship = 60")
        .await;
    world
        .stock(
            world.defender.planet_id,
            "rocket_launcher = 5, light_fighter = 2",
        )
        .await;
    world
        .client
        .execute(
            "UPDATE research SET weapons_technology = 3 WHERE user_id = $1",
            &[&world.defender.user_id],
        )
        .await
        .unwrap();
    for command in ["first", "second"] {
        world
            .launch(world.mission(command, "attack", "planet", &[("battleship", 30)]))
            .await
            .unwrap();
        world.make_due().await;
        world.tick().await;
    }

    let database = &world.database;
    let universe = world.universe_id;
    let list = database
        .combat_reports_for_user(&world.attacker.id, universe, None, 1)
        .await
        .unwrap();
    assert_eq!(list.len(), 1);
    let older = database
        .combat_reports_for_user(&world.attacker.id, universe, Some(list[0].id), 10)
        .await
        .unwrap();
    assert_eq!(older.len(), 1);
    assert!(older[0].id < list[0].id);
    let report_id = older[0].id.to_string();

    let attacker_view = database
        .combat_report_for_user(&world.attacker.id, universe, &report_id)
        .await
        .unwrap()
        .expect("attacker reads the report");
    let defender_view = database
        .combat_report_for_user(&world.defender.id, universe, &report_id)
        .await
        .unwrap()
        .expect("defender reads the report");
    assert_eq!(attacker_view.summary.role, "attacker");
    assert_eq!(attacker_view.summary.opponent.as_deref(), Some("Settler"));
    assert_eq!(defender_view.summary.role, "defender");
    assert_eq!(defender_view.summary.opponent.as_deref(), Some("Raider"));
    assert_eq!(attacker_view.attacker, defender_view.attacker);
    assert_eq!(attacker_view.defender, defender_view.defender);
    assert_eq!(attacker_view.rounds, defender_view.rounds);
    let defender = &attacker_view.defender;
    assert_eq!(
        defender.forces,
        Some(serde_json::json!({"light_fighter": 2, "rocket_launcher": 5}))
    );
    assert_eq!(
        defender.technology.as_ref().unwrap()["weapons_technology"],
        3
    );

    // The seed is there for staff and in nothing a player can read.
    let seed = world
        .client
        .query_one(
            "SELECT encode(battle_seed, 'hex') AS battle, encode(fleet.resolution_seed, 'hex') AS fleet
             FROM combat_reports JOIN fleets AS fleet ON fleet.id = fleet_id
             WHERE combat_reports.id = $1",
            &[&older[0].id],
        )
        .await
        .unwrap();
    let mut fleets = database
        .fleet_missions_for_user(&world.attacker.id, universe)
        .await
        .unwrap();
    fleets.extend(
        database
            .past_fleet_missions_for_user(&world.attacker.id, universe, None, 100)
            .await
            .unwrap(),
    );
    assert!(!fleets.is_empty());
    let mut readable = format!("{attacker_view:?}{defender_view:?}{fleets:?}");
    for fleet in &fleets {
        let events = database
            .fleet_mission_events_for_user(&world.attacker.id, universe, &fleet.id)
            .await
            .unwrap();
        readable.push_str(&format!("{events:?}"));
    }
    for player in [&world.attacker, &world.defender] {
        readable.push_str(&format!("{:?}", world.notices(player).await));
    }
    for column in ["battle", "fleet"] {
        assert!(!readable.contains(&seed.get::<_, String>(column)));
    }
    assert!(!readable.contains("seed"));

    // A third player, another universe and a made-up id all see nothing.
    for (user, universe, id) in [
        (&world.outsider.id, universe, report_id.as_str()),
        (&world.attacker.id, universe + 1, report_id.as_str()),
        (&world.attacker.id, universe, "999999"),
        (&world.attacker.id, universe, "1 OR 1=1"),
    ] {
        assert!(database
            .combat_report_for_user(user, universe, id)
            .await
            .unwrap()
            .is_none());
    }
    assert!(database
        .combat_reports_for_user(&world.outsider.id, universe, None, 10)
        .await
        .unwrap()
        .is_empty());
}

/// CMB-018: sharing is an act of somebody who fought. The alliance sees the battle
/// without the research of the others, and only as long as that member is in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_participant_shows_a_battle_to_the_alliance() {
    let world = World::create().await;
    let (raider, settler, member) = (&world.attacker, &world.defender, &world.outsider);
    world.stock(raider.planet_id, "battleship = 30").await;
    world.stock(settler.planet_id, "rocket_launcher = 5").await;
    world.research(raider, "weapons_technology = 4").await;
    world.research(settler, "weapons_technology = 3").await;
    world
        .launch(world.mission("raid", "attack", "planet", &[("battleship", 30)]))
        .await
        .unwrap();
    world.make_due().await;
    world.tick().await;
    let database = &world.database;
    let universe = world.universe_id;
    let report = database
        .combat_reports_for_user(&raider.id, universe, None, 1)
        .await
        .unwrap()
        .remove(0);
    let read = |player: &str| {
        let player = player.to_string();
        async move {
            database
                .combat_report_for_user(&player, universe, &report.id.to_string())
                .await
                .unwrap()
        }
    };
    let list = |player: &str| {
        let player = player.to_string();
        async move {
            database
                .shared_combat_reports_for_user(&player, universe, None, 10)
                .await
                .unwrap()
        }
    };

    assert_eq!(
        database
            .share_combat_report(raider.user_id, report.id)
            .await
            .unwrap(),
        ShareOutcome::NoAlliance
    );
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO alliances (name, tag, founder_id) VALUES ('Raiders', 'RAID', {0});
             INSERT INTO alliance_members (alliance_id, user_id)
             SELECT alliances.id, person FROM alliances, unnest(ARRAY[{0}, {1}]) AS person
             WHERE tag = 'RAID' ON CONFLICT DO NOTHING;",
            raider.user_id, member.user_id
        ))
        .await
        .unwrap();
    assert!(read(&member.id).await.is_none(), "nobody shared it yet");
    assert_eq!(
        database
            .share_combat_report(member.user_id, report.id)
            .await
            .unwrap(),
        ShareOutcome::NotFound,
        "only somebody who fought can share"
    );
    for _ in 0..2 {
        assert_eq!(
            database
                .share_combat_report(raider.user_id, report.id)
                .await
                .unwrap(),
            ShareOutcome::Done
        );
    }

    let shared = list(&member.id).await;
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0].shared_by, "Raider");
    assert_eq!(
        shared[0].summary, report,
        "seen from the side of the raider"
    );
    let seen = read(&member.id).await.expect("the alliance reads it");
    assert_eq!(seen.sharing, ReportSharing::By("Raider".to_string()));
    let own = read(&raider.id).await.unwrap();
    assert_eq!(
        own.sharing,
        ReportSharing::Own {
            in_alliance: true,
            shared: true
        }
    );
    assert_eq!(seen.attacker, own.attacker);
    assert_eq!(seen.defender.forces, own.defender.forces);
    assert_eq!(
        own.defender.technology.as_ref().unwrap()["weapons_technology"],
        3
    );
    assert_eq!(seen.defender.technology, None);
    for part in &seen.participants {
        assert_eq!(part.own_loot, None);
        assert_eq!(part.side == "defender", part.technology == json!({}));
    }
    // The strength of the shots would give the levels away.
    assert!(own.rounds.to_string().contains("firepower"));
    for hidden in ["firepower", "absorbed"] {
        assert!(!seen.rounds.to_string().contains(hidden));
    }
    // It is not among the reader's own battles, and the other side has no part in it.
    assert!(database
        .combat_reports_for_user(&member.id, universe, None, 10)
        .await
        .unwrap()
        .is_empty());
    assert!(list(&settler.id).await.is_empty());
    assert_eq!(
        read(&settler.id).await.unwrap().sharing,
        ReportSharing::Own {
            in_alliance: false,
            shared: false
        }
    );

    // Leaving ends it, and coming back to it does not need a second order.
    let membership = |present: bool| {
        let statement = if present {
            "INSERT INTO alliance_members (alliance_id, user_id)
             SELECT id, $1 FROM alliances WHERE tag = 'RAID'"
        } else {
            "DELETE FROM alliance_members WHERE user_id = $1"
        };
        let client = &world.client;
        let id = raider.user_id;
        async move { client.execute(statement, &[&id]).await.unwrap() }
    };
    membership(false).await;
    assert!(read(&member.id).await.is_none());
    assert!(list(&member.id).await.is_empty());
    membership(true).await;
    assert!(read(&member.id).await.is_some());

    database
        .stop_sharing_combat_report(member.user_id, report.id)
        .await
        .unwrap();
    assert!(read(&member.id).await.is_some(), "not the member's to end");
    database
        .stop_sharing_combat_report(raider.user_id, report.id)
        .await
        .unwrap();
    assert!(read(&member.id).await.is_none());
    assert!(read(&raider.id).await.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spy_report_shows_only_what_was_revealed() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "espionage_probe = 100")
        .await;
    world
        .stock(
            world.defender.planet_id,
            "cruiser = 7, solar_satellite = 3, plasma_turret = 2, shipyard = 6",
        )
        .await;
    let expected = [
        // One probe; the target's level is 0, so the score is the spy's level.
        (0, "resources", [false, false, false, false]),
        (2, "fleet", [true, false, false, false]),
        (4, "defense", [true, true, false, false]),
        (7, "buildings", [true, true, true, false]),
        (10, "research", [true, true, true, true]),
    ];
    for (level, detail, revealed) in expected {
        world
            .client
            .execute(
                "UPDATE research SET espionage_technology = $2 WHERE user_id = $1",
                &[&world.attacker.user_id, &level],
            )
            .await
            .unwrap();
        world
            .launch(world.mission(detail, "espionage", "planet", &[("espionage_probe", 1)]))
            .await
            .unwrap();
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
        let report = world
            .database
            .espionage_reports_for_user(&world.attacker.id, world.universe_id, None, 1)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(report.detail_level, detail);
        assert_eq!(report.target_username, "Settler");
        assert_eq!(
            [
                report.ships.is_some(),
                report.defenses.is_some(),
                report.buildings.is_some(),
                report.research.is_some()
            ],
            revealed
        );
        if let Some(ships) = &report.ships {
            assert_eq!(
                (&ships["cruiser"], &ships["solar_satellite"]),
                (&7.into(), &3.into())
            );
        }
        if let Some(defenses) = &report.defenses {
            assert_eq!(defenses["plasma_turret"], 2);
        }
        if let Some(buildings) = &report.buildings {
            assert_eq!(buildings["shipyard"], 6);
        }

        let id = report.id.to_string();
        let read = |user: &str| {
            let (database, user, id) = (world.database.clone(), user.to_string(), id.clone());
            let universe = world.universe_id;
            async move {
                database
                    .espionage_report_for_user(&user, universe, &id)
                    .await
                    .unwrap()
            }
        };
        assert_eq!(read(&world.attacker.id).await, Some(report));
        assert!(read(&world.defender.id).await.is_none(), "not the target");
        assert!(read(&world.outsider.id).await.is_none());
    }
    // The target knows of every visit and of nothing that was seen.
    let notices = world.notices(&world.defender).await;
    assert_eq!(notices.len(), expected.len());
    for (kind, facts) in notices {
        assert_eq!(kind, "espionage_detected");
        let mut keys = facts.as_object().unwrap().keys().collect::<Vec<_>>();
        keys.sort();
        assert_eq!(
            keys,
            ["counterEspionageChance", "event", "origin", "target"]
        );
    }
}

/// Steps 110 to 112 on a database that already has battles and fleets, and
/// once more after an interrupted deployment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_existing_database_keeps_its_reports_and_fleets() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(102).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash)
             VALUES ('Old', 'old@example.test', 'x'), ('Older', 'older@example.test', 'x');
             INSERT INTO planets (user_id, name, galaxy, system, position, universe_id)
             SELECT id, 'Home', 1, 1, 1, universe_id FROM users WHERE username = 'Old';
             INSERT INTO combat_reports
                 (attacker_id, defender_id, planet_galaxy, planet_system, planet_position,
                  rounds, winner, attacker_losses, defender_losses, battle_time, universe_id)
             SELECT a.id, d.id, 1, 1, 1, '[]', 'draw', '{}', '{}',
                    '2026-03-01 12:00:00', a.universe_id
             FROM users AS a, users AS d WHERE a.username = 'Old' AND d.username = 'Older';
             INSERT INTO fleets
                 (user_id, universe_id, command_id, request_fingerprint, resolution_seed,
                  mission_type, origin_planet_id, origin_galaxy, origin_system, origin_position,
                  target_kind, target_galaxy, target_system, target_position, arrival_time,
                  departed_at, unadjusted_arrives_at, arrives_at, returns_at, phase_due_at,
                  distance, fleet_speed, duration_seconds, ships)
             SELECT user_id, universe_id, 'old', decode(repeat('01', 32), 'hex'),
                    decode(repeat('02', 32), 'hex'), 'expedition', id, 1, 1, 1,
                    'expedition_slot', 1, 1, 16, now(),
                    now(), now() + INTERVAL '1 hour', now() + INTERVAL '1 hour',
                    now() + INTERVAL '2 hours', now() + INTERVAL '1 hour', 5, 5, 3600, '{}'
             FROM planets;",
        )
        .await
        .unwrap();
    db.migrate().await;
    for step in [
        include_str!("../../../database/sql/steps/110_fleet_reports.sql"),
        include_str!("../../../database/sql/steps/111_fleet_attempts.sql"),
        include_str!("../../../database/sql/steps/112_recalled_fleet_return.sql"),
    ] {
        client.batch_execute(step).await.expect("repeat the step");
    }
    let old = client
        .query_one(
            "SELECT users.id::TEXT AS id, universe_id FROM users WHERE username = 'Old'",
            &[],
        )
        .await
        .unwrap();
    let (user, universe) = (old.get::<_, String>("id"), old.get::<_, i64>("universe_id"));
    let report = db
        .database()
        .combat_reports_for_user(&user, universe, None, 10)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(report.fought_at_unix, 1_772_366_400);
    let detail = db
        .database()
        .combat_report_for_user(&user, universe, &report.id.to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.attacker.forces, None, "unknown, not empty");
    let fleet = client
        .query_one("SELECT failed_attempts, status FROM fleets", &[])
        .await
        .unwrap();
    assert_eq!(fleet.get::<_, i32>("failed_attempts"), 0);
    assert_eq!(fleet.get::<_, String>("status"), "outbound");
}
