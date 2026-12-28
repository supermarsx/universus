//! Every achievement is earned from what is stored, once, and paid once.

mod fleet_support;

use std::collections::BTreeSet;

use fleet_support::{Player, World};
use platform_db::{
    AchievementReward, AllianceFoundInput, BadgeChoice, GameplayQueueInput, SeasonState,
};
use platform_testkit::TestDatabase;

/// Raises a statistic of the attacker by rows as the game writes them.
async fn do_things(world: &World, stat: &str, from: i64, to: i64) {
    let (me, other, planet, universe) = (
        world.attacker.user_id,
        world.defender.user_id,
        world.attacker.planet_id,
        world.universe_id,
    );
    let fleet = |mission: &str, target: &str, hold: i64| {
        format!(
            "INSERT INTO fleets SELECT (jsonb_populate_record(template, jsonb_build_object(
                 'id', nextval(pg_get_serial_sequence('fleets', 'id')),
                 'command_id', gen_random_uuid(), 'mission_type', '{mission}',
                 'target_kind', '{target}', 'target_planet_id', NULL,
                 'target_position', CASE '{target}' WHEN 'planet' THEN 1 ELSE 16 END,
                 'hold_seconds', {hold}))).*
             FROM fleets AS template, generate_series({from} + 1, {to})
             WHERE template.command_id = 'template'"
        )
    };
    // Zero-hold launches from the fleets_sent cases stay outbound.
    let finish = "UPDATE fleets SET status = 'completed', terminal_at = now(),
                  arrival_resolved_at = now() WHERE status = 'outbound'
                  AND mission_type = 'expedition' AND hold_seconds > 0";
    let battle = |attacker: i32, defender: i32, winner: &str| {
        format!(
            "INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy,
                 planet_system, planet_position, rounds, winner, attacker_losses, defender_losses)
             SELECT {universe}, {attacker}, {defender}, 1, 1, 1, '[]', '{winner}', '{{}}', '{{}}'
             FROM generate_series({from} + 1, {to})"
        )
    };
    let produce = |resource: &str| {
        format!(
            "UPDATE planets SET production_counted_at = '-infinity' WHERE id = {planet};
             UPDATE planets SET {resource} = {resource} + {to} - {from},
                    metal_production_remainder = 0 WHERE id = {planet}"
        )
    };
    let sql = match stat {
        "fleets_sent" => fleet("expedition", "expedition_slot", 0),
        "expeditions_completed" => {
            format!("{}; {finish}", fleet("expedition", "expedition_slot", 60))
        }
        "long_expeditions" => {
            format!(
                "{}; {finish}",
                fleet("expedition", "expedition_slot", 172_800)
            )
        }
        "colonies_founded" => format!(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT {me}, {universe}, 'Colony', 7, number, 7
             FROM generate_series({from} + 1, {to}) AS number"
        ),
        "moons_gained" => format!(
            "WITH colonies AS (
                 INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
                 SELECT {me}, {universe}, 'Colony', 7, number, 8
                 FROM generate_series({from} + 1, {to}) AS number RETURNING id)
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, {me}, {universe}, 'Moon', 5000, 1 FROM colonies"
        ),
        "espionage_successes" => format!(
            "INSERT INTO espionage_reports (universe_id, spy_id, target_owner_id, target_kind,
                 target_galaxy, target_system, target_position, detail_level, probes_sent,
                 counter_espionage_chance, resources)
             SELECT {universe}, {me}, {other}, 'planet', 1, 1, 1, 'resources', 1, 0, '{{}}'
             FROM generate_series({from} + 1, {to})"
        ),
        "metal_produced" => produce("metal"),
        "crystal_produced" => produce("crystal"),
        "deuterium_produced" => produce("deuterium"),
        "highest_building_level" => format!(
            "INSERT INTO construction_queue (planet_id, building_type, level, end_time, metal_cost,
                 crystal_cost, deuterium_cost, status)
             VALUES ({planet}, 'metal_mine', {to}, now(), 0, 0, 0, 'processing');
             UPDATE construction_queue SET status = 'completed' WHERE status = 'processing'"
        ),
        "highest_research_level" => format!(
            "INSERT INTO research_queue (user_id, planet_id, research_type, level, end_time,
                 metal_cost, crystal_cost, deuterium_cost, status)
             VALUES ({me}, {planet}, 'energy_technology', {to}, now(), 0, 0, 0, 'processing');
             UPDATE research_queue SET status = 'completed' WHERE status = 'processing'"
        ),
        "units_built" => format!(
            "INSERT INTO shipyard_queue (planet_id, unit_type, quantity, end_time, metal_cost,
                 crystal_cost, deuterium_cost, status)
             VALUES ({planet}, 'small_cargo', {to} - {from}, now(), 0, 0, 0, 'processing');
             UPDATE shipyard_queue SET delivered_quantity = quantity, status = 'completed'
             WHERE status = 'processing'"
        ),
        "trades_completed" => format!(
            "INSERT INTO market_listings (universe_id, seller_id, buyer_id, command_id,
                 offered_resource, offered_amount, wanted_resource, wanted_amount, fee_amount,
                 fuel_reserved, small_cargo, large_cargo, expires_at, price_milli, status,
                 accepted_at)
             SELECT {universe}, {other}, {me}, 'trade-' || number, 'metal', 1,
                    'crystal', 1, 0, 1, 1, 0, now() + INTERVAL '1 day', 1000, 'under_way', now()
             FROM generate_series({from} + 1, {to}) AS number;
             UPDATE market_listings SET status = 'completed', ended_at = now()
             WHERE status = 'under_way'"
        ),
        "battles_won" => battle(me, other, "attacker"),
        "defences_won" => battle(other, me, "defender"),
        "alliances_joined" => format!(
            "WITH founded AS (INSERT INTO alliances (name, tag, founder_id)
                 VALUES ('Joined', 'JOIN', {other}) RETURNING id)
             INSERT INTO alliance_members (alliance_id, user_id) SELECT id, {me} FROM founded"
        ),
        "alliance_wars_won" => format!(
            "INSERT INTO alliances (name, tag, founder_id)
             VALUES ('Winners', 'WIN', {me}), ('Losers', 'LOSE', {other}) ON CONFLICT DO NOTHING;
             WITH fought AS (
                 INSERT INTO alliance_wars (attacker_alliance_id, defender_alliance_id, status,
                                            winner_alliance_id, ended_at)
                 SELECT winner.id, loser.id, 'ended', winner.id, now()
                 FROM alliances AS winner, alliances AS loser, generate_series({from} + 1, {to})
                 WHERE winner.tag = 'WIN' AND loser.tag = 'LOSE'
                 RETURNING id, winner_alliance_id, defender_alliance_id)
             INSERT INTO war_participants (war_id, user_id, alliance_id)
             SELECT id, {me}, winner_alliance_id FROM fought
             UNION ALL SELECT id, {other}, defender_alliance_id FROM fought"
        ),
        "season_podiums" => format!(
            "INSERT INTO ladders (code, name, description, universe_id, start_time, end_time)
             VALUES ('podium', 'Podium', '', {universe},
                     now() AT TIME ZONE 'UTC' - INTERVAL '1 day',
                     now() AT TIME ZONE 'UTC' - INTERVAL '1 second');
             INSERT INTO player_scores (user_id, total_score) VALUES ({me}, 10)
             ON CONFLICT (user_id) DO UPDATE SET total_score = 10;
             INSERT INTO ladder_entries (ladder_id, user_id) SELECT id, {me} FROM ladders"
        ),
        other => panic!("nothing produces {other}"),
    };
    world
        .client
        .batch_execute(&sql)
        .await
        .unwrap_or_else(|error| panic!("{stat}: {error:?}"));
    if stat == "season_podiums" {
        assert_eq!(world.database.advance_seasons().await.unwrap().closed, 1);
    }
}

async fn template_fleet(world: &World) {
    world
        .stock(world.attacker.planet_id, "small_cargo = 100")
        .await;
    world
        .launch(world.mission("template", "transport", "planet", &[("small_cargo", 1)]))
        .await
        .unwrap();
}

/// As if the attacker had never done anything. The ledger stays: it is what must
/// not pay twice.
async fn forget(world: &World) {
    world
        .client
        .batch_execute(
            "DELETE FROM planets WHERE name = 'Colony'; DELETE FROM market_listings;
             DELETE FROM player_events; DELETE FROM player_statistics;
             DELETE FROM user_achievements; DELETE FROM user_badges; DELETE FROM user_rewards;
             DELETE FROM notifications;
             DELETE FROM gameplay_modifiers WHERE source LIKE 'achievement:%';",
        )
        .await
        .unwrap();
}

async fn dark_matter(world: &World, player: &Player) -> i64 {
    world
        .number(&format!(
            "SELECT dark_matter::BIGINT FROM users WHERE id = {}",
            player.user_id
        ))
        .await
}

async fn booked(world: &World) -> i64 {
    world
        .number(&format!(
            "SELECT COALESCE(SUM(amount), 0)::BIGINT FROM dark_matter_ledger WHERE user_id = {}",
            world.attacker.user_id
        ))
        .await
}

/// ACH-001 to ACH-005: one short of the target earns nothing, the target earns
/// it, and neither repeated events nor several workers earn or pay it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_achievement_is_earned_and_paid_exactly_once() {
    let world = World::create().await;
    template_fleet(&world).await;
    let catalogue = world
        .database
        .achievement_catalogue_for_staff()
        .await
        .unwrap();
    assert_eq!(catalogue.len(), 175);
    let me = world.attacker.user_id;
    let mut paid_kinds = BTreeSet::new();
    for entry in &catalogue {
        let code = entry.code.as_deref().unwrap();
        let (stat, target) = (
            entry.statistic.as_deref().unwrap(),
            entry.threshold.unwrap(),
        );
        forget(&world).await;
        let before = dark_matter(&world, &world.attacker).await;
        let booked_before = booked(&world).await;
        let mine = || async {
            world
                .database
                .achievements_of(me)
                .await
                .unwrap()
                .into_iter()
                .find(|row| row.id == entry.id)
                .unwrap()
        };
        if target > 1 {
            do_things(&world, stat, 0, target - 1).await;
            let run = world.database.process_achievements().await.unwrap();
            assert_eq!(run.failed, 0, "{code}");
            let almost = mine().await;
            assert_eq!(almost.unlocked_at_unix, None, "{code} came too early");
            assert_eq!(
                almost.progress,
                (!entry.is_secret).then_some(target - 1),
                "{code}"
            );
        }
        do_things(&world, stat, target - 1, target).await;
        let runs = tokio::join!(
            world.database.process_achievements(),
            world.database.process_achievements(),
            world.database.process_achievements(),
        );
        for run in [runs.0, runs.1, runs.2] {
            assert_eq!(run.unwrap().failed, 0, "{code}");
        }
        // The same facts reported again.
        world
            .client
            .batch_execute(
                "INSERT INTO player_events (user_id, stat, source, amount)
                 SELECT user_id, stat, source, amount FROM player_events
                 ON CONFLICT DO NOTHING",
            )
            .await
            .unwrap();
        world.database.process_achievements().await.unwrap();

        let earned = mine().await;
        assert!(earned.unlocked_at_unix.is_some(), "{code} was not earned");
        assert_eq!(earned.progress, Some(target), "{code}");
        assert_eq!(earned.code.as_deref(), Some(code));
        if entry.is_secret {
            assert_eq!(earned.translations.as_object().unwrap().len(), 6);
            assert_eq!(earned.translations["en-US"]["name"], earned.name);
            assert_eq!(
                earned.translations["en-US"]["description"],
                earned.description
            );
            assert_eq!(earned.art, entry.art);
        }
        let count = |table: &str, condition: String| {
            world.number_owned(format!(
                "SELECT COUNT(*) FROM {table} WHERE user_id = {me} AND {condition}"
            ))
        };
        let posted = count(
            "dark_matter_ledger",
            format!("kind = 'achievement' AND reference = 'achievement:{code}'"),
        );
        // Trade milestones can unlock simultaneously for buyer and seller.
        let boosters = count(
            "gameplay_modifiers",
            format!("source = 'achievement:{code}'"),
        );
        match &earned.reward {
            Some(AchievementReward::DarkMatter(amount)) => {
                paid_kinds.insert("dark_matter");
                assert_eq!((posted.await, boosters.await), (1, 0), "{code}");
                assert!(*amount > 0);
            }
            Some(AchievementReward::Booster { .. }) => {
                paid_kinds.insert("booster");
                assert_eq!((posted.await, boosters.await), (0, 1), "{code}");
            }
            None => assert_eq!((posted.await, boosters.await), (0, 0), "{code}"),
        }
        assert_eq!(
            dark_matter(&world, &world.attacker).await - before,
            booked(&world).await - booked_before,
            "{code}: the ledger explains the balance"
        );
        assert_eq!(
            count("notifications", format!("metadata ->> 'code' = '{code}'")).await,
            1,
            "{code}: one notice"
        );
        if let Some(badge) = &earned.badge_code {
            let badges = world.database.badges_of(Some(me)).await.unwrap();
            assert!(
                badges
                    .iter()
                    .any(|held| held.code == *badge && held.earned_at_unix.is_some()),
                "{code}: badge"
            );
        }
    }
    assert_eq!(paid_kinds.len(), 2);
}

trait NumberOwned {
    async fn number_owned(&self, sql: String) -> i64;
}
impl NumberOwned for World {
    async fn number_owned(&self, sql: String) -> i64 {
        self.number(&sql).await
    }
}

/// The facts come from the game itself, not from rows of this test.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn playing_earns_achievements() {
    let world = World::create().await;
    forget(&world).await;
    let me = &world.attacker;
    world
        .stock(
            me.planet_id,
            "small_cargo = 10, colony_ship = 1, espionage_probe = 50, deathstar = 5,
             shipyard = 12, research_lab = 12",
        )
        .await;
    world
        .research(me, "astrophysics = 3, espionage_technology = 12")
        .await;
    let order = |item: &str, level: Option<i32>, quantity: Option<i64>| GameplayQueueInput {
        user_id: me.id.clone(),
        planet_id: me.planet_id.to_string(),
        item_type: item.to_string(),
        target_level: level,
        quantity,
        metal_cost: 100,
        crystal_cost: 100,
        deuterium_cost: 0,
        energy_required: 0,
        duration_seconds: 0,
    };
    let database = &world.database;
    for level in 1..=5 {
        database
            .gameplay_enqueue_building(&order("metal_mine", Some(level), None))
            .await
            .unwrap();
        database.process_due_gameplay_queues(100).await.unwrap();
    }
    for level in 1..=3 {
        database
            .gameplay_enqueue_research(&order("energy_technology", Some(level), None))
            .await
            .unwrap();
        database.process_due_gameplay_queues(100).await.unwrap();
    }
    database
        .found_alliance(
            me.user_id,
            &AllianceFoundInput {
                name: "Builders".to_string(),
                tag: "BLD".to_string(),
                description: String::new(),
                planet_id: me.planet_id,
            },
        )
        .await
        .unwrap();

    let mut colony = world.mission(
        "colony",
        "colonize",
        "empty_coordinate",
        &[("colony_ship", 1)],
    );
    colony.target_position = 9;
    let mut away = world.mission(
        "away",
        "expedition",
        "expedition_slot",
        &[("small_cargo", 5)],
    );
    away.target_position = 16;
    away.hold_seconds = 172_800;
    world
        .setting(
            "fleet.expedition_outcomes",
            r#"{"nothing": 100, "metal": 0, "darkMatter": 0, "shipLoss": 0}"#,
        )
        .await;
    for input in [
        colony,
        away,
        world.mission("spy", "espionage", "planet", &[("espionage_probe", 50)]),
        world.mission("raid", "attack", "planet", &[("deathstar", 5)]),
    ] {
        world.launch(input).await.unwrap();
    }
    for _ in 0..4 {
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
    }
    database.process_achievements().await.unwrap();
    let earned: BTreeSet<String> = database
        .achievements_of(me.user_id)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.unlocked_at_unix.is_some())
        .filter_map(|row| row.code)
        .collect();
    for code in [
        "first_fleet",
        "first_colony",
        "pathfinder",
        "secret_expedition",
        "eyes_in_the_dark",
        "first_victory",
        "foundations",
        "apprentice",
        "alliance_member",
    ] {
        assert!(earned.contains(code), "{code} is missing from {earned:?}");
    }
    assert!(database
        .achievements_of(world.outsider.user_id)
        .await
        .unwrap()
        .iter()
        .all(|row| row.unlocked_at_unix.is_none()));
}

/// What mines yield counts, and what arrives in any other way does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mines_produce_and_deliveries_do_not() {
    let world = World::create().await;
    let me = &world.attacker;
    world
        .client
        .batch_execute(&format!(
            "UPDATE planets SET metal = 0, metal_mine = 10, solar_plant = 20,
                    metal_storage = 10, last_resource_update = now() - INTERVAL '10 hours'
             WHERE id = {id};
             UPDATE planets SET crystal = crystal + 5000000 WHERE id = {id}",
            id = me.planet_id
        ))
        .await
        .unwrap();
    let planet = world
        .database
        .gameplay_planet_for_user(&me.id, &me.planet_id.to_string())
        .await
        .unwrap()
        .unwrap();
    world.database.process_achievements().await.unwrap();
    let produced = |resource: &str| {
        format!(
            "SELECT COALESCE(MAX(value), 0)::BIGINT FROM player_statistics
             WHERE user_id = {} AND stat = '{resource}_produced'",
            me.user_id
        )
    };
    let metal = world.number(&produced("metal")).await;
    assert!(metal > 1_000, "{metal}");
    assert_eq!(metal, planet.metal, "from an empty store");
    assert!(world.number(&produced("crystal")).await < 10_000);
}

#[tokio::test]
async fn achievement_rates_count_each_eligible_player_in_this_universe_once() {
    let world = World::create().await;
    let me = world.attacker.user_id;
    let db = &world.database;
    let public = db.achievement_catalogue().await.unwrap();
    assert!(public.iter().all(|row| row.completion.is_none()));
    let entry = public.iter().find(|row| !row.is_secret).unwrap().id;
    let counts = || async {
        db.achievements_of(me)
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.id == entry)
            .unwrap()
            .completion
    };
    assert_eq!(counts().await, Some((0, 3)));
    world.client.batch_execute(&format!(
        "INSERT INTO universes (name, speed, registration_open) VALUES ('Far', 1, TRUE);
         INSERT INTO users (username, email, password_hash, universe_id)
             SELECT 'Visitor', 'visitor@example.test', 'x', id FROM universes WHERE name = 'Far';
         INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT id, universe_id, 'Colony', 2, 1, 1 FROM users WHERE username IN ('Raider', 'Visitor');
         INSERT INTO user_achievements (user_id, achievement_id, unlocked_at)
             SELECT id, {entry}, CASE WHEN username <> 'Settler' THEN now() END FROM users
             WHERE username IN ('Raider', 'Visitor', 'Settler', 'Bystander');
         UPDATE users SET vacation_mode = TRUE WHERE username = 'Raider';
         UPDATE users SET is_bot = TRUE, show_bot_badge = FALSE WHERE username = 'Bystander';"
    )).await.unwrap();
    assert_eq!(counts().await, Some((1, 2)));
    world
        .client
        .batch_execute("UPDATE users SET is_banned = TRUE WHERE username = 'Raider'")
        .await
        .unwrap();
    assert_eq!(counts().await, Some((0, 1)));
}

/// ACH-004 and ACH-006.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_stays_secret_until_it_is_earned() {
    let world = World::create().await;
    let me = world.attacker.user_id;
    let database = &world.database;
    for list in [
        database.achievement_catalogue().await.unwrap(),
        database.achievements_of(me).await.unwrap(),
    ] {
        let secrets: Vec<_> = list.iter().filter(|row| row.is_secret).collect();
        assert_eq!(secrets.len(), 16);
        for hidden in &secrets {
            assert_eq!(hidden.translations, serde_json::json!({}));
            assert_eq!(hidden.art, None);
            assert_eq!(hidden.code, None);
            assert_eq!(hidden.threshold, None);
            assert_eq!(hidden.progress, None);
        }
        let secret = secrets[0];
        assert_eq!(secret.name, "Secret");
        assert_eq!(secret.completion, None);
        let shown = format!("{secret:?}");
        assert!(
            !shown.contains("expedition") && !shown.contains("Silence"),
            "{shown}"
        );
        assert_eq!((secret.points, &secret.reward), (None, &None));
    }
    assert!(!database
        .badges_of(Some(me))
        .await
        .unwrap()
        .iter()
        .any(|badge| badge.code == "voyager"));

    let secret = database
        .achievement_catalogue_for_staff()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.is_secret)
        .unwrap();
    assert_eq!(
        database.grant_achievement(me, secret.id, "staff:1").await,
        Ok(Some(true))
    );
    assert_eq!(
        database.grant_achievement(me, secret.id, "staff:1").await,
        Ok(Some(false))
    );
    assert_eq!(database.grant_achievement(me, 9_999, "x").await, Ok(None));
    assert_eq!(
        database.grant_achievement(9_999, secret.id, "x").await,
        Ok(None)
    );
    let mine = database.achievements_of(me).await.unwrap();
    assert_eq!(
        mine.iter()
            .find(|row| row.id == secret.id)
            .unwrap()
            .completion,
        Some((1, 3))
    );
    assert!(mine.iter().any(|row| row.name == "The Long Silence"));
    let others = database
        .achievements_of(world.defender.user_id)
        .await
        .unwrap();
    assert!(others.iter().all(|row| row.name != "The Long Silence"));
}

/// ACH-007.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_player_shows_up_to_three_own_badges() {
    let world = World::create().await;
    let me = world.attacker.user_id;
    let database = &world.database;
    for badge in 1..=4 {
        assert_eq!(database.grant_badge(me, badge).await, Ok(Some(true)));
        assert_eq!(database.grant_badge(me, badge).await, Ok(Some(false)));
    }
    let shown = || async {
        database
            .player_profile(world.universe_id, me, world.defender.user_id)
            .await
            .unwrap()
            .unwrap()
            .badges
            .iter()
            .map(|badge| badge.id)
            .collect::<Vec<_>>()
    };
    let mut automatic = shown().await;
    automatic.sort();
    assert_eq!(automatic, [1, 2, 3, 4]);
    assert_eq!(
        database.show_badges(me, &[4, 1, 2]).await,
        Ok(BadgeChoice::Saved)
    );
    assert_eq!(shown().await, [4, 1, 2]);
    assert_eq!(
        database.show_badges(me, &[2, 4]).await,
        Ok(BadgeChoice::Saved)
    );
    assert_eq!(
        database.show_badges(me, &[1, 2, 3, 4]).await,
        Ok(BadgeChoice::Invalid)
    );
    assert_eq!(
        database.show_badges(me, &[1, 9]).await,
        Ok(BadgeChoice::NotEarned)
    );
    assert_eq!(shown().await, [2, 4], "a refused choice changes nothing");
}

/// ACH-014: an entry that is new or switched on again counts the past, and one
/// that is switched off earns nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_entry_counts_what_was_done_before() {
    let world = World::create().await;
    forget(&world).await;
    world
        .client
        .batch_execute("UPDATE achievements SET is_active = FALSE WHERE code = 'first_victory'")
        .await
        .unwrap();
    do_things(&world, "battles_won", 0, 3).await;
    // The three-victory career badge remains active while first_victory is off.
    assert_eq!(
        world
            .database
            .process_achievements()
            .await
            .unwrap()
            .unlocked,
        1
    );
    world
        .client
        .batch_execute(
            "UPDATE achievements SET is_active = TRUE WHERE code = 'first_victory';
             INSERT INTO achievements (code, name, description, points, stat, threshold)
             VALUES ('three', 'Three', 'Win three battles', 5, 'battles_won', 3)",
        )
        .await
        .unwrap();
    assert_eq!(
        world
            .database
            .process_past_achievements()
            .await
            .unwrap()
            .unlocked,
        2
    );
    assert_eq!(
        world
            .database
            .process_past_achievements()
            .await
            .unwrap()
            .unlocked,
        0
    );
}

/// Erasure takes what a player did and earned; late events do not bring it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_erased_player_leaves_no_progress() {
    let world = World::create().await;
    do_things(&world, "battles_won", 0, 1).await;
    world.database.process_achievements().await.unwrap();
    world.database.take_ranking_snapshot().await.unwrap();
    world
        .client
        .batch_execute(&format!(
            "ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent;
             UPDATE users SET privacy_erased_at = now(), username = 'erased-1' WHERE id = {}",
            world.attacker.user_id
        ))
        .await
        .unwrap();
    do_things(&world, "battles_won", 1, 2).await;
    world.database.process_achievements().await.unwrap();
    for table in [
        "player_events",
        "player_statistics",
        "user_achievements",
        "user_badges",
        "user_rewards",
        "player_ranking_history",
    ] {
        assert_eq!(
            world
                .number(&format!(
                    "SELECT COUNT(*) FROM {table} WHERE user_id = {}",
                    world.attacker.user_id
                ))
                .await,
            0,
            "{table}"
        );
    }
}

/// ACH-008 and ACH-009: the ranking freezes once, and each reward is paid once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_season_ends_once_and_pays_once() {
    let world = World::create().await;
    let (first, second, third) = (&world.attacker, &world.defender, &world.outsider);
    world
        .client
        .batch_execute(&format!(
            "DELETE FROM player_scores;
             INSERT INTO player_scores (user_id, total_score)
             VALUES ({}, 100), ({}, 5000), ({}, 10);
             UPDATE users SET created_at = now() - INTERVAL '10 days';
             INSERT INTO ladders (code, name, description, universe_id, start_time, end_time,
                                  rewards)
             VALUES ('s1', 'Season 1', '', {},
                     now() AT TIME ZONE 'UTC' - INTERVAL '1 day',
                     now() AT TIME ZONE 'UTC' + INTERVAL '1 day',
                     '[{{\"toRank\": 1, \"darkMatter\": 1000, \"cosmetic\": \"veteran-avatar\"}}, {{\"toRank\": 2, \"darkMatter\": 0, \"cosmetic\": \"doomer-avatar\"}}]')",
            first.user_id, second.user_id, third.user_id, world.universe_id
        ))
        .await
        .unwrap();
    let database = &world.database;
    let season = database.seasons(world.universe_id, false).await.unwrap()[0].clone();
    assert_eq!(season.state, SeasonState::Running);
    database.advance_seasons().await.unwrap();
    world
        .client
        .batch_execute(&format!(
            "UPDATE player_scores SET total_score = total_score + 300 WHERE user_id = {};
             UPDATE player_scores SET total_score = total_score + 200 WHERE user_id = {}",
            first.user_id, second.user_id
        ))
        .await
        .unwrap();
    let live = database
        .season_standings(world.universe_id, season.id, Some(third.user_id), 10)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        live.top.iter().map(|row| row.score).collect::<Vec<_>>(),
        [300, 200]
    );
    assert_eq!(live.own, None, "nothing gained, not ranked");

    let before = dark_matter(&world, first).await;
    let original = dark_matter(&world, second).await;
    world
        .client
        .execute(
            "INSERT INTO player_cosmetics (user_id, cosmetic_code, kind, source)
        VALUES ($1,'doomer-avatar','avatar','earlier')",
            &[&second.user_id],
        )
        .await
        .unwrap();
    world
        .client
        .batch_execute("UPDATE ladders SET end_time = now() AT TIME ZONE 'UTC'")
        .await
        .unwrap();
    let runs = tokio::join!(database.advance_seasons(), database.advance_seasons());
    let runs = [runs.0.unwrap(), runs.1.unwrap()];
    assert_eq!(runs.iter().map(|run| run.closed).sum::<u64>(), 1);
    let last = database.advance_seasons().await.unwrap();
    assert_eq!(
        runs.iter().map(|run| run.rewards_paid).sum::<u64>() + last.rewards_paid,
        2
    );
    assert_eq!(dark_matter(&world, first).await - before, 1_000);

    assert_eq!(dark_matter(&world, second).await, original);
    let rows = world.client.query("SELECT reward_cosmetic_granted, source, reference FROM ladder_entries
        JOIN player_cosmetics USING (user_id) WHERE ladder_id=$1 AND cosmetic_code=reward_cosmetic ORDER BY rank",&[&season.id]).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].get::<_, bool>(0));
    assert_eq!(rows[0].get::<_, &str>(1), "season");
    assert_eq!(rows[0].get::<_, &str>(2), season.id.to_string());
    assert!(!rows[1].get::<_, bool>(0));
    assert_eq!(rows[1].get::<_, &str>(1), "earlier");

    // Frozen: a later score changes nothing, and an erased player keeps the
    // place without the name.
    world
        .client
        .batch_execute(&format!(
            "UPDATE player_scores SET total_score = 9000000 WHERE user_id = {};
             ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent;
             UPDATE users SET privacy_erased_at = now(), username = 'erased-9' WHERE id = {}",
            third.user_id, second.user_id
        ))
        .await
        .unwrap();
    let standings = database
        .season_standings(world.universe_id, season.id, None, 10)
        .await
        .unwrap()
        .unwrap();
    assert!(standings.season.ranking_is_final);
    assert_eq!(standings.top.len(), 2);
    assert_eq!(
        standings.top[0].reward_cosmetic.as_deref(),
        Some("veteran-avatar")
    );
    assert_eq!(standings.top[0].player.as_ref().unwrap().0, first.user_id);
    assert_eq!(
        (standings.top[1].rank, &standings.top[1].player),
        (2, &None)
    );
    assert_eq!(
        database
            .season_standings(world.universe_id + 1, season.id, None, 10)
            .await,
        Ok(None),
        "another universe does not see it"
    );
}

/// ACH-014 for a database that was in use before achievements were.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upgrade_counts_what_is_already_stored() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(160).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Old', 'old@example.test', 'x', 1), ('Foe', 'foe@example.test', 'x', 1);
             INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT id, 1, 'Home', 1, id, 1 FROM users;
             INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT id, 1, 'Colony', 2, 1, 1 FROM users WHERE username = 'Old';
             INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy,
                 planet_system, planet_position, rounds, winner, attacker_losses, defender_losses)
             SELECT 1, old.id, foe.id, 1, 1, 1, '[]', 'attacker', '{}', '{}'
             FROM users AS old, users AS foe, generate_series(1, 100)
             WHERE old.username = 'Old' AND foe.username = 'Foe';",
        )
        .await
        .unwrap();
    db.migrate().await;
    let database = db.database();
    let user: i32 = client
        .query_one("SELECT id FROM users WHERE username = 'Old'", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(database.process_achievements().await.unwrap().failed, 0);
    let earned: Vec<String> = database
        .achievements_of(user)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.unlocked_at_unix.is_some())
        .filter_map(|row| row.code)
        .collect();
    assert_eq!(
        earned,
        [
            "first_colony",
            "first_victory",
            "battle_hardened",
            "career_first_victory_1",
            "career_first_victory_2",
            "career_first_victory_3",
            "career_first_victory_4",
            "career_first_victory_5"
        ]
    );
}
