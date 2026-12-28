//! Computer players at work, against a real database.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use adapter_provider_bot::{decide, Action, Personality};
use app_bot_api::play::{look, play_due_bots, Played, TURNS_AT_ONCE};
use platform_db::{Database, MarketFilter};
use tokio::sync::Semaphore;

#[path = "../../platform-db/tests/bot_support/mod.rs"]
mod bot_support;
use bot_support::Yard;

async fn play(database: &Database) -> Played {
    let places = Arc::new(Semaphore::new(TURNS_AT_ONCE));
    let played = play_due_bots(database, &places, Duration::from_secs(60))
        .await
        .expect("play");
    assert_eq!((played.failed, played.remaining), (0, 0));
    played
}

/// `steps` times `minutes` of the game, with a turn for every bot in each.
async fn live(yard: &Yard, steps: u32, minutes: i64) -> Played {
    let mut total = Played::default();
    for _ in 0..steps {
        yard.pass(minutes * 60).await;
        yard.tick().await;
        let played = play(&yard.database).await;
        total.processed += played.processed;
        total.acted += played.acted;
        total.refused += played.refused;
    }
    total
}

/// Every order in the game belongs to exactly one turn, and nothing was taken
/// that was not there.
async fn check_books(yard: &Yard) {
    for (kind, orders) in [
        (
            "build",
            "construction_queue JOIN planets ON planets.id = planet_id
                   JOIN bots ON bots.user_id = planets.user_id",
        ),
        (
            "research",
            "research_queue AS entry JOIN bots ON bots.user_id = entry.user_id",
        ),
        (
            "launch",
            "fleets JOIN bots USING (user_id) WHERE command_id LIKE 'bot-%'",
        ),
    ] {
        assert_eq!(
            yard.number(&format!("SELECT COUNT(*) FROM {orders}")).await,
            yard.number(&format!(
                "SELECT COUNT(*) FROM bot_turns WHERE kind = '{kind}' AND state = 'done'"
            ))
            .await,
            "{kind}"
        );
    }
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM planets WHERE LEAST(metal, crystal, deuterium) < 0")
            .await,
        0
    );
}

async fn kinds(yard: &Yard, bot: i32) -> BTreeSet<String> {
    yard.client
        .query(
            "SELECT DISTINCT why FROM bot_turns WHERE user_id = $1 AND state = 'done'",
            &[&bot],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

async fn report(yard: &Yard) {
    for row in yard
        .client
        .query(
            "SELECT bot.personality || ' ' || why || ' ' || turn.state || ' '
                    || COUNT(*) || COALESCE(' ' || MAX(detail), '')
             FROM bot_turns AS turn JOIN bots AS bot USING (user_id)
             GROUP BY bot.personality, why, turn.state ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
    {
        println!("{}", row.get::<_, String>(0));
    }
}

/// Planets of somebody who has played for some weeks.
const GROWN: &str = "metal = 200000, crystal = 150000, deuterium = 100000,
    metal_mine = 16, crystal_mine = 14, deuterium_synthesizer = 12, solar_plant = 19,
    robotics_factory = 6, shipyard = 6, research_lab = 6, metal_storage = 6,
    crystal_storage = 6, deuterium_tank = 5, small_cargo = 20, large_cargo = 20,
    light_fighter = 60, cruiser = 20, espionage_probe = 10, recycler = 5, colony_ship = 1,
    last_resource_update = clock_timestamp()";

async fn grown(yard: &Yard, only: &str) {
    yard.run(&format!(
        "INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
         UPDATE planets SET {GROWN} WHERE {only};
         UPDATE research SET energy_technology = 5, combustion_drive = 6, impulse_drive = 4,
                laser_technology = 5, ion_technology = 2, espionage_technology = 4,
                computer_technology = 5, astrophysics = 4, weapons_technology = 3,
                shielding_technology = 3, armor_technology = 3;
         UPDATE config_parameters SET current_value = 'false'
         WHERE parameter_key = 'combat.noob_protection_enabled';"
    ))
    .await;
}

/// BOT-005: a bot left alone for days develops, with orders that the game accepts.
#[tokio::test(flavor = "multi_thread")]
async fn bots_left_alone_for_days_develop_their_planets() {
    let yard = Yard::create().await;
    yard.bots(6, None, 8).await;
    let total = live(&yard, 4 * 24, 60).await;
    println!("{total:?}");
    report(&yard).await;
    assert_eq!(total.refused, 0, "an order that the game does not accept");
    check_books(&yard).await;
    for row in yard
        .client
        .query(
            "SELECT bot.personality, planet.metal_mine, planet.crystal_mine, planet.solar_plant,
                    score.total_score::BIGINT
             FROM bots AS bot JOIN planets AS planet USING (user_id)
             JOIN player_scores AS score USING (user_id)",
            &[],
        )
        .await
        .unwrap()
    {
        let personality: String = row.get(0);
        let levels = (
            row.get::<_, i32>(1),
            row.get::<_, i32>(2),
            row.get::<_, i32>(3),
        );
        println!("{personality} {levels:?} {}", row.get::<_, i64>(4));
        assert!(
            levels.0 >= 8 && levels.1 >= 6 && levels.2 >= 8,
            "{personality}: {levels:?}"
        );
    }
}

/// UNI-010: while a merge is announced bots start nothing that flies or trades,
/// and that is no fault and no refusal. They build on.
#[tokio::test(flavor = "multi_thread")]
async fn bots_stay_on_the_ground_while_a_merge_is_announced() {
    let yard = Yard::create().await;
    yard.bots(6, None, 8).await;
    grown(&yard, "TRUE").await;
    yard.client
        .batch_execute(
            "UPDATE universes SET landing_until = now() + INTERVAL '30 days',
                 landing_notice = '{\"en-US\": \"Soon\"}'",
        )
        .await
        .unwrap();
    let total = live(&yard, 24, 60).await;
    report(&yard).await;
    assert!(total.acted > 0);
    assert_eq!(total.refused, 0);
    let started = "SELECT (SELECT COUNT(*) FROM fleets) + (SELECT COUNT(*) FROM market_listings)";
    assert_eq!(yard.number(started).await, 0);
    // The same bots fly as soon as they may.
    yard.client
        .batch_execute("UPDATE universes SET landing_until = NULL, landing_notice = NULL")
        .await
        .unwrap();
    live(&yard, 24, 60).await;
    assert!(yard.number(started).await > 0);
}

/// BOT-002: what they do differs, once they can do more than build.
#[tokio::test(flavor = "multi_thread")]
async fn personalities_play_differently() {
    let yard = Yard::create().await;
    let mut bots = Vec::new();
    for personality in Personality::ALL {
        let name = personality.as_str();
        bots.push((name, yard.bots(1, Some(name), 9).await[0]));
    }
    let person = yard.person("Neighbour").await;
    // Everybody within reach, the person with much to take and nothing to defend it.
    yard.run(
        "UPDATE planets AS home SET galaxy = 1, system = 1 + place.number / 8,
                position = 4 + place.number % 8
         FROM (SELECT id, (row_number() OVER (ORDER BY id))::INTEGER AS number FROM planets)
              AS place
         WHERE place.id = home.id",
    )
    .await;
    grown(&yard, "user_id IN (SELECT user_id FROM bots)").await;
    yard.run(&format!(
        "UPDATE planets SET metal = 900000, crystal = 900000, metal_storage = 8,
                crystal_storage = 8 WHERE user_id = {}",
        person.id
    ))
    .await;
    let total = live(&yard, 60, 30).await;
    println!("{total:?}");
    report(&yard).await;
    check_books(&yard).await;
    for row in yard
        .client
        .query(
            "SELECT format('%s -> %s: %s %s probes, %s, ships %s, defences %s',
                           spy_id, target_owner_id, detail_level, probes_sent, resources,
                           ships IS NOT NULL, defenses)
             FROM espionage_reports ORDER BY id",
            &[],
        )
        .await
        .unwrap()
    {
        println!("{}", row.get::<_, String>(0));
    }
    let mut done = std::collections::BTreeMap::new();
    for (name, bot) in bots {
        done.insert(name, kinds(&yard, bot).await);
    }
    let does = |name: &str, what: &str| done[name].contains(what);
    assert!(does("aggressive", "spies"));
    assert!(does("explorer", "explores"));
    assert!(does("trader", "offers_a_trade") || does("trader", "accepts_a_trade"));
    assert!(does("defensive", "defends"));
    for peaceful in ["miner", "trader", "explorer", "defensive"] {
        assert!(!does(peaceful, "raids"), "{peaceful}");
    }
    // BOT-007, counted from the flights themselves.
    assert_eq!(
        yard.number(
            "SELECT COUNT(*) FROM fleets AS one JOIN fleets AS two
               ON two.user_id = one.user_id AND two.target_owner_id = one.target_owner_id
              AND two.id > one.id AND two.departed_at < one.departed_at + INTERVAL '1 day'
             JOIN bots ON bots.user_id = one.user_id
             WHERE one.mission_type = 'attack' AND two.mission_type = 'attack'"
        )
        .await,
        0
    );
    assert!(
        yard.number(&format!(
            "SELECT COALESCE(MAX(near), 0) FROM (
                 SELECT COUNT(*) OVER (ORDER BY departed_at
                     RANGE BETWEEN INTERVAL '23 hours 59 minutes' PRECEDING AND CURRENT ROW)
                     AS near
                 FROM fleets WHERE mission_type = 'attack' AND target_owner_id = {}) AS days",
            person.id
        ))
        .await
            <= 3
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_aggressive_bot_spies_and_then_raids_a_rich_neighbour_once() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("app_bot_api=debug")
        .with_test_writer()
        .try_init();
    let yard = Yard::create().await;
    let bot = yard.bots(1, Some("aggressive"), 10).await[0];
    let person = yard.person("Neighbour").await;
    yard.run(&format!(
        "UPDATE planets SET galaxy = 1, system = 1, position = 4 WHERE user_id = {bot};
         UPDATE planets SET galaxy = 1, system = 1, position = 6 WHERE user_id = {};",
        person.id
    ))
    .await;
    grown(&yard, &format!("user_id = {bot}")).await;
    yard.run(&format!(
        "UPDATE planets SET metal = 900000, crystal = 900000, metal_storage = 8,
                crystal_storage = 8 WHERE user_id = {0};
         UPDATE research SET espionage_technology = 0 WHERE user_id = {0}",
        person.id
    ))
    .await;
    live(&yard, 24, 30).await;
    report(&yard).await;
    println!(
        "{}",
        yard.text("SELECT COALESCE(string_agg(result::TEXT, ' '), 'nothing') FROM fleets")
            .await
    );
    let flights = async |mission: &str| {
        yard.number(&format!(
            "SELECT COUNT(*) FROM fleets WHERE mission_type = '{mission}'
               AND target_owner_id = {}",
            person.id
        ))
        .await
    };
    assert_eq!(
        (flights("espionage").await, flights("attack").await),
        (1, 1)
    );
    // The person can see what was taken, and so can anti-cheat.
    assert_eq!(
        yard.number(&format!(
            "SELECT COUNT(*) FROM bot_resource_flows
             WHERE player_id = {} AND bot_id = {bot} AND kind = 'loot' AND NOT to_player",
            person.id
        ))
        .await,
        1
    );
}

/// Attacked, broke, full, on vacation, banned and protected.
#[tokio::test(flavor = "multi_thread")]
async fn bots_play_sensibly_in_trouble() {
    let yard = Yard::create().await;
    let bots = yard.bots(5, Some("miner"), 10).await;
    let [attacked, broke, full, away, banned] = bots[..] else {
        panic!("five bots")
    };
    let raider = yard.person("Raider").await;
    grown(&yard, "TRUE").await;
    let home = yard.home(attacked).await;
    yard.database
        .launch_fleet(platform_db::FleetLaunchInput {
            user_id: raider.id.to_string(),
            universe_id: 1,
            command_id: "trouble-1".to_string(),
            mission_type: "attack".to_string(),
            source_kind: platform_db::FleetSourceKind::Planet,
            origin_planet_id: raider.planet_id.to_string(),
            origin_moon_id: None,
            target_kind: "planet".to_string(),
            target_galaxy: home.place.0,
            target_system: home.place.1,
            target_position: home.place.2,
            acs_group_id: None,
            ships: [("light_fighter".to_string(), 60)].into(),
            cargo_metal: 0,
            cargo_crystal: 0,
            cargo_deuterium: 0,
            speed_percent: 100,
            hold_seconds: 0,
        })
        .await
        .unwrap();
    // It is minutes away.
    let left = yard
        .number("SELECT EXTRACT(EPOCH FROM arrives_at - now())::BIGINT FROM fleets")
        .await;
    // A real incoming warning can interrupt sleep. It must not grant an
    // instant reaction, bypass the defence switch or reschedule other work.
    yard.run(
        "UPDATE bots SET next_turn_at = now() + interval '12 hours',
        active_from_hour = (extract(hour FROM now() AT TIME ZONE 'UTC')::int + 6) % 24,
        active_hours = 1",
    )
    .await;
    assert_eq!(yard.database.due_bots().await.unwrap(), 0);
    yard.pass(left - 400).await;
    yard.run("UPDATE bots SET next_turn_at = now() + interval '12 hours'")
        .await;
    yard.run(r#"UPDATE bots SET capabilities = '{"defend":false}'"#)
        .await;
    assert_eq!(yard.database.due_bots().await.unwrap(), 0);
    yard.run("UPDATE bots SET capabilities = '{}'").await;
    assert_eq!(yard.database.due_bots().await.unwrap(), 1);
    let alert = play(&yard.database).await;
    assert_eq!((alert.processed, alert.acted), (1, 1));
    assert!(kinds(&yard, attacked).await.contains("saves_from_attack"));
    assert_eq!(yard.number(&format!(
        "SELECT COUNT(*) FROM fleets escape JOIN fleets hostile ON hostile.target_owner_id=escape.user_id
         WHERE escape.user_id={attacked} AND escape.mission_type='expedition'
           AND escape.returns_at>hostile.arrives_at AND escape.cargo_deuterium>0"
    )).await, 1);
    assert!(yard.database.claim_bot_turn().await.unwrap().is_none());
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM bots WHERE next_turn_at > now() + interval '11 hours'")
            .await,
        5
    );
    yard.run("UPDATE bots SET active_hours = 24").await;
    yard.run(&format!(
        "UPDATE planets SET metal = 0, crystal = 0, deuterium = 0, metal_mine = 0,
                crystal_mine = 0, deuterium_synthesizer = 0,
                last_resource_update = clock_timestamp() WHERE user_id = {broke};
         UPDATE planets SET metal = 1000000, crystal = 1000000, deuterium = 1000000,
                last_resource_update = clock_timestamp() WHERE user_id = {full};
         UPDATE users SET vacation_mode = TRUE, vacation_started_at = now() WHERE id = {away};
         UPDATE users SET is_banned = TRUE WHERE id = {banned};"
    ))
    .await;
    let mut total = Played::default();
    for _ in 0..12 {
        yard.run("UPDATE bots SET next_turn_at = now()").await;
        let played = play(&yard.database).await;
        total.acted += played.acted;
        total.refused += played.refused;
    }
    report(&yard).await;
    assert_eq!(total.refused, 0);
    check_books(&yard).await;
    // It does not leave its ships and goods to the raider.
    let safe = yard
        .number(&format!(
            "SELECT COUNT(*) FROM fleets WHERE user_id = {attacked}"
        ))
        .await;
    let why = kinds(&yard, attacked).await;
    println!("attacked: {why:?}, {safe} fleets");
    assert!(
        safe > 0 || why.contains("defends") || why.contains("saves_from_attack"),
        "{why:?}"
    );
    for (bot, name) in [(broke, "broke"), (away, "away"), (banned, "banned")] {
        let turns = yard
            .number(&format!(
                "SELECT COUNT(*) FROM bot_turns WHERE user_id = {bot} AND state = 'done'"
            ))
            .await;
        assert_eq!(turns, 0, "{name}");
    }
    assert!(!kinds(&yard, full).await.is_empty());
    // They come back when they can. The one without anything has free levels of
    // nothing, so it waits for its mines, which a new player has too.
    yard.run(&format!(
        "UPDATE users SET vacation_mode = FALSE, vacation_started_at = NULL, is_banned = FALSE;
         UPDATE planets SET metal = 500, crystal = 500 WHERE user_id = {broke}"
    ))
    .await;
    live(&yard, 3, 60).await;
    for bot in [broke, away, banned] {
        assert!(!kinds(&yard, bot).await.is_empty(), "{bot}");
    }
}

/// Workers die in the middle of turns, again and again.
#[tokio::test(flavor = "multi_thread")]
async fn killed_workers_do_nothing_twice() {
    let yard = Yard::create().await;
    yard.bots(8, None, 10).await;
    grown(&yard, "TRUE").await;
    let mut cut = 0;
    for round in 0..30_u64 {
        yard.run("UPDATE bots SET next_turn_at = now() - INTERVAL '1 second'")
            .await;
        let database = yard.db.database();
        let worker = tokio::spawn(async move {
            let places = Arc::new(Semaphore::new(TURNS_AT_ONCE));
            play_due_bots(&database, &places, Duration::from_secs(20)).await
        });
        // Killed a moment after a bot has written down what it is about to do.
        while !worker.is_finished()
            && yard
                .number(
                    "SELECT COUNT(*) FROM bot_turns
                     WHERE state = 'planned' AND created_at > now() - INTERVAL '1 minute'",
                )
                .await
                == 0
        {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        if round % 2 == 0 {
            tokio::time::sleep(Duration::from_millis(round * 8)).await;
            worker.abort();
            cut += u32::from(worker.await.is_err());
        } else {
            // Or after the order, before the bot can write that it is done: that
            // write waits for this lock, and dies with its connection.
            let mut other = yard.db.client().await;
            let lock = other.transaction().await.unwrap();
            lock.execute(
                "SELECT 1 FROM bot_turns WHERE state = 'planned' FOR UPDATE",
                &[],
            )
            .await
            .unwrap();
            const WAITING: &str = "FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'
                   AND query LIKE '%UPDATE bot_turns%'";
            for _ in 0..200 {
                if yard.number(&format!("SELECT COUNT(*) {WAITING}")).await > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            worker.abort();
            cut += u32::from(worker.await.is_err());
            yard.number(&format!(
                "SELECT COUNT(pg_terminate_backend(pid)) {WAITING}"
            ))
            .await;
            lock.rollback().await.unwrap();
        }
        // What the dead worker had sent may still arrive.
        tokio::time::sleep(Duration::from_millis(500)).await;
        yard.pass(120).await;
        yard.tick().await;
    }
    yard.run("UPDATE bots SET next_turn_at = now()").await;
    play(&yard.database).await;
    report(&yard).await;
    println!("{cut} workers died");
    assert!(cut > 5);
    for state in ["done", "lost"] {
        let judged = yard
            .number(&format!(
                "SELECT COUNT(*) FROM bot_turns
                 WHERE detail = 'the worker stopped' AND state = '{state}'"
            ))
            .await;
        println!("{judged} cut turns were {state}");
        assert!(judged > 0, "{state}");
    }
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM bot_turns WHERE state = 'planned'")
            .await,
        0
    );
    check_books(&yard).await;
}

/// BOT-006, with a world as the database gives it.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_state_and_seed_give_the_same_decision() {
    let yard = Yard::create().await;
    yard.bots(6, None, 4).await;
    grown(&yard, "TRUE").await;
    let mut decided = 0;
    while let Some(turn) = yard.database.claim_bot_turn().await.unwrap() {
        let first = look(&yard.database, &turn).await.unwrap().unwrap().world;
        let again = look(&yard.db.database(), &turn)
            .await
            .unwrap()
            .unwrap()
            .world;
        for number in 0..20 {
            let choice = decide(&first, &turn.profile, number);
            let same = decide(&again, &turn.profile, number);
            assert_eq!(
                (choice.why, choice.action.key()),
                (same.why, same.action.key())
            );
            decided += u32::from(choice.action != Action::Rest);
        }
        turn.finish(None).await.unwrap();
    }
    assert!(decided > 60, "{decided}");
}

/// BOT-004: wherever a player is named.
#[tokio::test(flavor = "multi_thread")]
async fn the_mark_is_where_names_are() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, Some("trader"), 10).await[0];
    let person = yard.person("Reader").await;
    grown(&yard, "TRUE").await;
    let home = yard.home(bot).await;
    let slots = yard
        .database
        .galaxy_system(1, person.id, home.place.0, home.place.1)
        .await
        .unwrap();
    let owner = slots
        .iter()
        .find(|slot| slot.position == home.place.2)
        .and_then(|slot| slot.planet.as_ref())
        .map(|planet| planet.owner.clone())
        .unwrap();
    assert!(owner.ends_with(" [BOT]"), "{owner}");
    yard.database
        .create_market_listing(
            bot,
            &platform_db::MarketListingInput {
                command_id: "mark-listing".to_string(),
                planet_id: home.planet_id,
                offered_resource: "metal".to_string(),
                offered_amount: 3_000,
                wanted_resource: "crystal".to_string(),
                wanted_amount: 2_000,
                ships: platform_db::CargoShips {
                    small_cargo: 0,
                    large_cargo: 1,
                },
            },
        )
        .await
        .unwrap();
    let (listings, _) = yard
        .database
        .market_listings(
            person.id,
            &MarketFilter {
                page: 1,
                page_size: 10,
                ..MarketFilter::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(listings.len(), 1);
    assert_eq!(listings[0].seller_name, Some(owner));
}

#[tokio::test]
async fn scouts_only_use_their_own_current_reports_about_the_current_owner() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, Some("aggressive"), 10).await[0];
    let victim = yard.person("Neighbour").await.id;
    let other = yard.person("Other").await.id;
    yard.run(&format!("UPDATE planets SET galaxy=1,system=1,position=4 WHERE user_id={bot};
                      UPDATE planets SET galaxy=1,system=1,position=6,metal=900000 WHERE user_id={victim};")).await;
    let turn = yard.database.claim_bot_turn().await.unwrap().unwrap();
    let intel = async || {
        look(&yard.database, &turn)
            .await
            .unwrap()
            .unwrap()
            .world
            .targets
            .into_iter()
            .find(|t| t.place.galaxy == 1 && t.place.system == 1 && t.place.position == 6)
            .unwrap()
            .report
    };
    assert!(intel().await.is_none());
    let insert = |spy: i32, owner: i32, age: i32| {
        format!(
        "INSERT INTO espionage_reports (universe_id,spy_id,target_owner_id,target_kind,
         target_galaxy,target_system,target_position,detail_level,probes_sent,counter_espionage_chance,
         resources,ships,defenses,created_at) VALUES (1,{spy},{owner},'planet',1,1,6,'defense',3,0,
         '{{\"metal\":13000}}','{{}}','{{}}',now()-interval '{age} minutes')")
    };
    yard.run(&insert(other, victim, 1)).await;
    yard.run(&insert(bot, other, 1)).await;
    yard.run(&insert(bot, victim, 31)).await;
    assert!(intel().await.is_none());
    yard.run(&insert(bot, victim, 2)).await;
    assert_eq!(intel().await.unwrap().stock[0], 13000);
    turn.finish(None).await.unwrap();
}
