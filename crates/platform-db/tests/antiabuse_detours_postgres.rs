//! What goes from one account to another on other ways than a transport, and
//! programs that hide (ANT-004, ANT-005), with real battles where it matters.
//! All of it is for staff: nothing here bans.

mod fleet_support;

use fleet_support::{Player, World};
use platform_db::RequestCounts;
use serde_json::Value;

async fn world() -> World {
    let world = World::create().await;
    for (player, points) in [
        (&world.attacker, 2_000),
        (&world.defender, 9_000),
        (&world.outsider, 9_000),
    ] {
        run(
            &world,
            &format!(
                "INSERT INTO player_scores (user_id, total_score) VALUES ({0}, {points})
                 ON CONFLICT (user_id) DO UPDATE SET total_score = {points}",
                player.user_id
            ),
        )
        .await;
    }
    world
}

async fn run(world: &World, sql: &str) {
    world.client.batch_execute(sql).await.unwrap();
}

/// What is found by looking at everything until now, and that nobody was banned.
async fn found(world: &World) -> Vec<(i32, Option<i32>, String, i32, bool, Value)> {
    let pass = world.database.antiabuse_pass().await.unwrap();
    assert_eq!((pass.bans, pass.left_out, pass.failed), (0, 0, 0));
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM account_suspensions")
            .await,
        0
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM antiabuse_findings WHERE is_strong OR action LIKE '%ban'")
            .await,
        0
    );
    world
        .client
        .query(
            "SELECT user_id, other_id, rule_key, severity, case_id IS NOT NULL AS has_case, evidence
             FROM antiabuse_findings ORDER BY id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.get(0),
                row.get(1),
                row.get(2),
                row.get(3),
                row.get(4),
                row.get(5),
            )
        })
        .collect()
}

fn words(evidence: &Value) -> &str {
    evidence["explanation"].as_str().unwrap()
}

async fn passages(world: &World) -> Vec<(i32, i32, String, i64)> {
    world
        .client
        .query(
            "SELECT from_id, to_id, way, value FROM antiabuse_passages ORDER BY at, way",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3)))
        .collect()
}

async fn fly(world: &World, from: &Player, mission: &str, target: &str, ships: &[(&str, i64)]) {
    let command = platform_auth::generate_secure_id()[..20].to_string();
    let mut input = world.mission(&command, mission, target, ships);
    input.user_id = from.id.clone();
    input.origin_planet_id = from.planet_id.to_string();
    world.launch(input).await.unwrap();
}

async fn alliance_of(world: &World, one: &Player, other: &Player) {
    run(
        world,
        &format!(
            "INSERT INTO alliances (id, name, tag, founder_id) VALUES (7, 'North', 'NRTH', {0});
             INSERT INTO alliance_members (alliance_id, user_id) VALUES (7, {0}), (7, {1})
             ON CONFLICT DO NOTHING;",
            one.user_id, other.user_id
        ),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn fleets_sent_to_die_for_their_debris_are_a_case_after_four_times() {
    let world = world().await;
    let (loser, winner) = (&world.attacker, &world.defender);
    alliance_of(&world, loser, winner).await;
    world
        .stock(winner.planet_id, "battleship = 1000, recycler = 200")
        .await;
    for round in 1..=4 {
        world.stock(loser.planet_id, "cruiser = 100").await;
        fly(&world, loser, "attack", "planet", &[("cruiser", 100)]).await;
        world.make_due().await;
        world.tick().await;
        fly(&world, winner, "harvest", "debris", &[("recycler", 60)]).await;
        world.make_due().await;
        world.tick().await;
        let found = found(&world).await;
        assert_eq!(
            found.len(),
            usize::from(round == 4),
            "round {round}: {found:?}"
        );
    }
    let kept = passages(&world).await;
    assert_eq!(kept.len(), 4, "{kept:?}");
    assert!(kept
        .iter()
        .all(|one| (one.0, one.1, one.2.as_str())
            == (loser.user_id, winner.user_id, "hopeless_attack")));
    let (user, other, rule, severity, has_case, evidence) = found(&world).await.remove(0);
    assert_eq!((user, other), (loser.user_id, Some(winner.user_id)));
    assert_eq!(
        (rule.as_str(), severity, has_case),
        ("arranged_battles", 3, true)
    );
    let words = words(&evidence);
    assert!(
        words.contains("4 attacks lost nearly the whole fleet")
            && words.contains("a person has to look at the battle reports"),
        "{words}"
    );
    // Looking again finds nothing new.
    assert_eq!(found(&world).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stock_left_to_an_attacker_counts_only_if_its_owner_was_there() {
    let world = world().await;
    let (raider, victim) = (&world.attacker, &world.defender);
    world
        .stock(raider.planet_id, "cruiser = 500, large_cargo = 500")
        .await;
    for was_there in [false, true] {
        let fleet = [("cruiser", 100), ("large_cargo", 100)];
        fly(&world, raider, "attack", "planet", &fleet).await;
        run(
            &world,
            "ALTER TABLE fleets DISABLE TRIGGER USER;
             UPDATE fleets SET departed_at = departed_at - INTERVAL '1 hour'
             WHERE status = 'outbound';
             ALTER TABLE fleets ENABLE TRIGGER USER;",
        )
        .await;
        if was_there {
            run(
                &world,
                &format!(
                    "INSERT INTO research_queue (user_id, planet_id, research_type, level,
                            start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status)
                     VALUES ({}, {}, 'energy_technology', 1,
                             now() AT TIME ZONE 'UTC' - INTERVAL '30 minutes',
                             now() AT TIME ZONE 'UTC', 0, 0, 0, 'completed')",
                    victim.user_id, victim.planet_id
                ),
            )
            .await;
        }
        world.make_due().await;
        world.tick().await;
        assert!(found(&world).await.is_empty(), "one battle is no sign");
        let kept = passages(&world).await;
        assert_eq!(kept.len(), usize::from(was_there), "{kept:?}");
        // The order of the second round falls into the warning of the first too.
        run(&world, "DELETE FROM combat_reports").await;
    }
    let kept = passages(&world).await;
    assert_eq!(
        (kept[0].0, kept[0].1, kept[0].2.as_str()),
        (victim.user_id, raider.user_id, "left_to_be_taken")
    );
    assert!(kept[0].3 > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_robbed_player_is_never_accused_and_the_raider_only_if_they_know_each_other() {
    let world = world().await;
    let (raider, victim, stranger) = (&world.defender, &world.attacker, &world.outsider);
    alliance_of(&world, raider, victim).await;
    for robbed in [victim, stranger] {
        gifts(
            &world,
            robbed.user_id,
            raider.user_id,
            "left_to_be_taken",
            9,
            1,
        )
        .await;
    }
    // Each battle is worth more than the 40% of a day of production that count.
    run(&world, "UPDATE antiabuse_passages SET value = value * 5").await;
    let found = found(&world).await;
    assert!(!found.is_empty());
    for (user, other, rule, severity, _, evidence) in &found {
        assert_eq!(*severity, 3);
        assert_eq!((*user, *other), (raider.user_id, Some(victim.user_id)));
        assert_eq!(rule, "arranged_battles");
        assert!(words(evidence).contains("this player gained by the same other one"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn debris_for_a_third_one_counts_unless_the_fighters_came_for_it() {
    let world = world().await;
    let (loser, winner, third) = (&world.attacker, &world.defender, &world.outsider);
    world
        .stock(winner.planet_id, "battleship = 1000, recycler = 100")
        .await;
    world.stock(third.planet_id, "recycler = 100").await;
    for fighters_come in [false, true] {
        world.stock(loser.planet_id, "cruiser = 100").await;
        fly(&world, loser, "attack", "planet", &[("cruiser", 100)]).await;
        world.make_due().await;
        world.tick().await;
        if fighters_come {
            fly(&world, winner, "harvest", "debris", &[("recycler", 1)]).await;
            world.make_due().await;
            world.tick().await;
        }
        fly(&world, third, "harvest", "debris", &[("recycler", 20)]).await;
        world.make_due().await;
        world.tick().await;
    }
    assert!(found(&world).await.is_empty());
    let kept = passages(&world).await;
    let ways: Vec<(i32, i32, &str)> = kept
        .iter()
        .map(|one| (one.0, one.1, one.2.as_str()))
        .collect();
    assert_eq!(
        ways,
        [
            (loser.user_id, third.user_id, "debris_left"),
            (loser.user_id, winner.user_id, "hopeless_attack")
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_that_always_takes_the_loot_of_joint_attacks_is_a_case() {
    let world = world().await;
    let (leader, guest) = (&world.attacker, &world.outsider);
    world.stock(leader.planet_id, "cruiser = 500").await;
    for _ in 0..8 {
        fly(&world, leader, "attack", "planet", &[("cruiser", 50)]).await;
        world.make_due().await;
        world.tick().await;
    }
    // The guest in each of them, as a joint attack writes it down.
    run(
        &world,
        &format!(
            "UPDATE combat_report_participants SET loot_metal = 0, loot_crystal = 0,
                    loot_deuterium = 0 WHERE side = 'attacker';
             INSERT INTO combat_report_participants (report_id, side, slot, user_id, technology,
                    forces, losses, cargo_capacity, cargo_kept, loot_metal)
             SELECT report_id, side, 1, {}, technology, '{{\"large_cargo\": 5}}', '{{}}', 125000, 0,
                    100000
             FROM combat_report_participants WHERE side = 'attacker'",
            guest.user_id
        ),
    )
    .await;
    let found = found(&world).await;
    assert_eq!(found.len(), 1, "{found:?}");
    let (user, other, rule, severity, has_case, evidence) = &found[0];
    assert_eq!((*user, *other), (leader.user_id, Some(guest.user_id)));
    assert_eq!(
        (rule.as_str(), *severity, *has_case),
        ("joint_attacks", 3, true)
    );
    assert!(words(evidence).contains("in 8 joint attacks"), "{evidence}");
}

/// A gift every day worth a third of a day of production, as the scan has kept it.
async fn gifts(world: &World, from: i32, to: i32, way: &str, days: i32, hours: i32) {
    run(
        world,
        &format!(
            "INSERT INTO antiabuse_passages (from_id, to_id, way, at, value)
             SELECT {from}, {to}, '{way}', now() - INTERVAL '1 minute' - INTERVAL '{hours} hours'
                    - day * INTERVAL '1 day', 900
             FROM generate_series(0, {days}) AS day"
        ),
    )
    .await;
}

async fn more_players(world: &World, count: i32) -> Vec<i32> {
    let mut players = Vec::new();
    for number in 0..count {
        let account = world
            .database
            .register_account_with_starting_state(platform_db::AccountCreateInput {
                username: format!("Feeder{number}"),
                email: format!("feeder{number}@example.test"),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
        players.push(account.id.parse().unwrap());
    }
    players
}

#[tokio::test(flavor = "multi_thread")]
async fn several_ways_a_player_in_between_and_a_ring_are_found() {
    let world = world().await;
    let (one, two, three) = (
        world.attacker.user_id,
        world.defender.user_id,
        world.outsider.user_id,
    );
    // Three ways to the same account.
    for way in ["transport", "trade", "depot"] {
        gifts(&world, one, two, way, 6, 0).await;
    }
    let seen = found(&world).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!((seen[0].0, seen[0].1), (one, Some(two)));
    assert_eq!(
        (seen[0].2.as_str(), seen[0].3, seen[0].4),
        ("detours", 3, true)
    );
    assert!(
        words(&seen[0].5).contains("on 3 different ways"),
        "{:?}",
        seen[0].5
    );

    // Through a third account.
    run(
        &world,
        "TRUNCATE antiabuse_findings, antiabuse_passages; DELETE FROM antiabuse_scan_state",
    )
    .await;
    gifts(&world, one, three, "transport", 6, 5).await;
    gifts(&world, three, two, "transport", 6, 0).await;
    let seen = found(&world).await;
    let chain: Vec<_> = seen
        .iter()
        .filter(|one| one.5.get("throughPlayerId").is_some())
        .collect();
    assert_eq!(chain.len(), 1, "{seen:?}");
    assert_eq!((chain[0].0, chain[0].1), (one, Some(two)));
    assert_eq!(chain[0].5["throughPlayerId"], three);

    // Four small accounts that only feed one.
    run(
        &world,
        "TRUNCATE antiabuse_findings, antiabuse_passages; DELETE FROM antiabuse_scan_state",
    )
    .await;
    for feeder in more_players(&world, 4).await {
        gifts(&world, feeder, two, "transport", 11, 0).await;
    }
    let seen = found(&world).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!((seen[0].0, seen[0].1, seen[0].3), (two, None, 3));
    assert_eq!(found(&world).await.len(), 1, "and only once");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_game_keeps_as_passages_leaves_bots_and_restricted_accounts_out() {
    let world = world().await;
    let (giver, taker) = (&world.attacker, &world.defender);
    world.stock(giver.planet_id, "large_cargo = 100").await;
    let send = || async {
        let command = platform_auth::generate_secure_id()[..20].to_string();
        let mut input = world.mission(&command, "transport", "planet", &[("large_cargo", 10)]);
        input.cargo_metal = 100_000;
        world.launch(input).await.unwrap();
        world.make_due().await;
        world.tick().await;
    };
    let look = || async { world.database.antiabuse_pass().await.unwrap() };
    send().await;
    look().await;
    let kept = passages(&world).await;
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (kept[0].0, kept[0].1, kept[0].2.as_str()),
        (giver.user_id, taker.user_id, "transport")
    );
    run(&world, "ALTER TABLE users DROP CONSTRAINT users_bot_mark").await;
    for state in ["is_bot", "privacy_restriction_active"] {
        let set = |value: &str| {
            format!(
                "UPDATE users SET {state} = {value} WHERE id = {}",
                taker.user_id
            )
        };
        send().await;
        run(&world, &set("TRUE")).await;
        run(&world, "TRUNCATE antiabuse_passages").await;
        look().await;
        // The first transport is a quarter of an hour old and is seen again too.
        assert_eq!(passages(&world).await.len(), 0, "{state}");
        run(&world, &set("FALSE")).await;
    }
    run(
        &world,
        &format!(
            "INSERT INTO antiabuse_passages (from_id, to_id, way, at, value)
             VALUES ({0}, {1}, 'trade', now() - INTERVAL '181 days', 1),
                    ({0}, {1}, 'trade', now() - INTERVAL '179 days', 1);
             INSERT INTO antiabuse_request_days (user_id, day)
             VALUES ({0}, current_date - 182), ({0}, current_date - 178)",
            giver.user_id, taker.user_id
        ),
    )
    .await;
    assert_eq!(world.database.forget_old_antiabuse_data().await.unwrap(), 2);
}

/// Research with pauses of ten to twenty minutes from morning to midnight.
async fn careful(world: &World, player: i32) {
    run(
        world,
        &format!(
            "INSERT INTO research_queue (user_id, planet_id, research_type, level, start_time,
                    end_time, metal_cost, crystal_cost, deuterium_cost, status)
             SELECT {player}, (SELECT id FROM planets WHERE user_id = {player} LIMIT 1),
                    'energy_technology', 1, at, at, 0, 0, 0, 'completed'
             FROM (SELECT date_trunc('day', now() AT TIME ZONE 'UTC') - day * INTERVAL '1 day'
                          + INTERVAL '8 hours' + SUM(600 + (step * step * 7919 + day * 101) % 600)
                                OVER (PARTITION BY day ORDER BY step) * INTERVAL '1 second' AS at
                   FROM generate_series(1, 12) AS day, generate_series(1, 60) AS step) AS moment"
        ),
    )
    .await;
}

async fn request_days(world: &World, player: i32, opened: i32) {
    let today = world
        .number("SELECT ((now() AT TIME ZONE 'UTC')::DATE - DATE '1970-01-01')::BIGINT")
        .await as i32;
    let days: Vec<RequestCounts> = (1..=12)
        .map(|back| RequestCounts {
            user_id: player,
            day: today - back,
            orders: 60,
            ordered: 4,
            opened,
            ..RequestCounts::default()
        })
        .collect();
    world.database.add_request_counts(&days).await.unwrap();
}

/// The program beside harmless calls of an assistant is seen, and what the
/// assistant itself did is not (MCP-022).
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_program_is_a_case_and_an_assistant_is_none() {
    let world = world().await;
    let (program, assisted, person) = (
        world.attacker.user_id,
        world.defender.user_id,
        world.outsider.user_id,
    );
    for player in [program, assisted, person] {
        careful(&world, player).await;
    }
    request_days(&world, program, 0).await;
    request_days(&world, person, 4).await;
    // The assistant ordered all of it; the program has one that only reads.
    for (player, tool) in [(assisted, "start_research"), (program, "get_research")] {
        run(
            &world,
            &format!(
                "INSERT INTO mcp_calls (occurred_at, server, universe_id, user_id, tool, arguments,
                        decision, reason, result, duration_ms)
                 SELECT start_time AT TIME ZONE 'UTC' - INTERVAL '300 milliseconds', 'player',
                        universe_id, user_id, '{tool}', '{{}}', 'allow', 'rule', 'done', 1400
                 FROM research_queue JOIN users ON users.id = user_id WHERE user_id = {player}"
            ),
        )
        .await;
    }
    let seen = found(&world).await;
    let cases: Vec<_> = seen.iter().filter(|one| one.4).collect();
    // The scan catches up day by day, so later days may make another one.
    assert!(!cases.is_empty(), "{seen:?}");
    assert!(cases
        .iter()
        .all(|one| (one.0, one.2.as_str(), one.3) == (program, "hidden_automation", 3)));
    let words = words(&cases[0].5);
    assert!(
        words.contains("without ever loading the page") && words.contains("a person has to look"),
        "{words}"
    );
    assert!(seen.iter().all(|one| one.0 != assisted), "{seen:?}");

    // Another look on the same days repeats nothing.
    run(
        &world,
        "UPDATE antiabuse_scan_state SET looked_at = now() - INTERVAL '25 hours'",
    )
    .await;
    assert_eq!(found(&world).await.len(), seen.len());
}

/// An id that only looks like one of an assistant hides nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_fleet_counts_as_sent_by_an_assistant_only_if_the_server_wrote_that_down() {
    let world = world().await;
    let sent = [("mcp-forged-0001", false), ("mcp-written-0002", true)];
    world
        .stock(world.attacker.planet_id, "small_cargo = 10")
        .await;
    for (command, is_written) in sent {
        let input = world.mission(command, "transport", "planet", &[("small_cargo", 1)]);
        world.launch(input).await.unwrap();
        if is_written {
            run(
                &world,
                &format!(
                    "INSERT INTO mcp_commands (user_id, command_id, universe_id, tool, fingerprint,
                            arguments)
                     VALUES ({}, '{}', {}, 'send_fleet', decode(repeat('00', 32), 'hex'), '{{}}')",
                    world.attacker.user_id,
                    &command[4..],
                    world.universe_id
                ),
            )
            .await;
        }
    }
    // A clock for days, all under the name of an assistant: 330 fleets each.
    run(
        &world,
        "ALTER TABLE fleets DISABLE TRIGGER USER;
         INSERT INTO fleets
         SELECT copied.* FROM fleets AS known
         CROSS JOIN generate_series(1, 330) AS i
         CROSS JOIN LATERAL jsonb_populate_record(known, jsonb_build_object(
             'id', nextval(pg_get_serial_sequence('fleets', 'id')),
             'command_id', known.command_id || '-' || i,
             'departed_at', known.departed_at - i * INTERVAL '10 minutes')) AS copied;
         INSERT INTO mcp_commands (user_id, command_id, universe_id, tool, fingerprint, arguments)
         SELECT user_id, substr(command_id, 5), universe_id, 'send_fleet',
                decode(repeat('00', 32), 'hex'), '{}'
         FROM fleets WHERE command_id LIKE 'mcp-written-0002-%';
         ALTER TABLE fleets ENABLE TRIGGER USER;",
    )
    .await;
    // The same fleets, had an assistant sent them.
    let written = "INSERT INTO mcp_commands (user_id, command_id, universe_id, tool, fingerprint,
                       arguments)
                   SELECT user_id, substr(command_id, 5), universe_id, 'send_fleet',
                          decode(repeat('00', 32), 'hex'), '{}'
                   FROM fleets WHERE command_id LIKE 'mcp-forged%'";
    let look = || async {
        world.database.antiabuse_pass().await.unwrap();
        world
            .number("SELECT COUNT(*) FROM antiabuse_findings WHERE rule_key = 'automation'")
            .await
    };
    assert_eq!(look().await, 1, "the forged ones count");
    run(
        &world,
        &format!(
            "TRUNCATE antiabuse_findings; DELETE FROM antiabuse_scan_state;
             DELETE FROM account_suspensions;
             UPDATE users SET is_banned = FALSE; {written}"
        ),
    )
    .await;
    assert_eq!(look().await, 0, "the written ones do not");
}

/// Two accounts on one network whose fleets always leave together. Two who only
/// share the network are not in step.
#[tokio::test(flavor = "multi_thread")]
async fn accounts_that_act_at_the_same_moments_are_named_to_staff() {
    let world = world().await;
    let (one, other, third) = (&world.attacker, &world.defender, &world.outsider);
    for (player, target) in [(one, third), (other, third), (third, one)] {
        world.stock(player.planet_id, "small_cargo = 10").await;
        let mut input = world.mission("template", "transport", "planet", &[("small_cargo", 1)]);
        input.user_id = player.id.clone();
        input.origin_planet_id = player.planet_id.to_string();
        (
            input.target_galaxy,
            input.target_system,
            input.target_position,
        ) = target.coordinates;
        world.launch(input).await.unwrap();
    }
    // The third one keeps a rhythm of its own.
    run(
        &world,
        &format!(
            "ALTER TABLE fleets DISABLE TRIGGER USER;
             INSERT INTO fleets
             SELECT copied.* FROM fleets AS known
             CROSS JOIN generate_series(0, 11) AS day CROSS JOIN generate_series(1, 40) AS step
             CROSS JOIN LATERAL jsonb_populate_record(known, jsonb_build_object(
                 'id', nextval(pg_get_serial_sequence('fleets', 'id')),
                 'command_id', 'copy-' || day || '-' || step,
                 'departed_at', known.departed_at - day * INTERVAL '1 day'
                     - (step * 900 + (step * step * 7919 + day * 101) % 800
                        + CASE WHEN known.user_id = {}
                               THEN (step * step * step * 31 + day * 977) % 797
                               ELSE known.user_id % 3 END) * INTERVAL '1 second')) AS copied;
             ALTER TABLE fleets ENABLE TRIGGER USER;
             INSERT INTO antiabuse_access (user_id, universe_id, day, network_digest, device_digest)
             SELECT id, universe_id, (now() AT TIME ZONE 'UTC')::DATE - day,
                    decode(repeat('07', 32), 'hex'), ''
             FROM users CROSS JOIN generate_series(0, 13) AS day",
            world.outsider.user_id
        ),
    )
    .await;
    let seen = found(&world).await;
    let named: Vec<_> = seen
        .iter()
        .filter(|one| one.4 && one.5.get("inStepWith").is_some())
        .map(|one| (one.0, one.5["inStepWith"].clone()))
        .collect();
    let (one, other) = (world.attacker.user_id, world.defender.user_id);
    assert!(
        named.contains(&(one, serde_json::json!([other]))),
        "{seen:?}"
    );
    assert!(
        named.contains(&(other, serde_json::json!([one]))),
        "{seen:?}"
    );
    assert!(named.iter().all(|one| one.0 != world.outsider.user_id));
}
