//! Computer players: who plays them, what they may not do, and what staff can
//! do with them (BOT-001 to BOT-010).

use std::collections::BTreeSet;
use std::time::Duration;

use platform_db::{
    quotes, AuthSessionCreateInput, BotChange, BotPlan, BotScope, BotTurn,
    CommunicationEvidenceKey, Database, FleetLaunchInput, FleetSourceKind, FleetWriteError,
    MessageSendInput, MissileLaunchInput, NewBots, RuleBan, StaffChange, StaffError, UniverseActor,
};
use platform_testkit::TestDatabase;
use serde_json::json;

mod bot_support;
use bot_support::{Person, Yard};

fn plan(kind: &'static str, action: serde_json::Value) -> BotPlan {
    BotPlan {
        kind,
        key: format!("{kind}:test"),
        action,
        why: "test",
    }
}

async fn claim(database: &Database) -> BotTurn {
    database
        .claim_bot_turn()
        .await
        .unwrap()
        .expect("a bot is due")
}

fn reset_seed() -> platform_auth::ActionTokenSeed {
    platform_auth::ActionTokenKey::new(vec![3; 32])
        .unwrap()
        .generate("password_reset")
}

/// What a killed worker leaves: the connection is gone, nothing is finished.
fn kill(turn: BotTurn) {
    drop(turn);
}

fn flight(
    universe_id: i64,
    command: &str,
    from: &Person,
    to: &Person,
    mission: &str,
) -> FleetLaunchInput {
    let ship = if mission == "espionage" {
        "espionage_probe"
    } else {
        "light_fighter"
    };
    FleetLaunchInput {
        user_id: from.id.to_string(),
        universe_id,
        command_id: command.to_string(),
        mission_type: mission.to_string(),
        source_kind: FleetSourceKind::Planet,
        origin_planet_id: from.planet_id.to_string(),
        origin_moon_id: None,
        target_kind: "planet".to_string(),
        target_galaxy: to.place.0,
        target_system: to.place.1,
        target_position: to.place.2,
        acs_group_id: None,
        ships: [(ship.to_string(), 1)].into(),
        cargo_metal: 0,
        cargo_crystal: 0,
        cargo_deuterium: 0,
        speed_percent: 100,
        hold_seconds: 0,
    }
}

/// Ships and fuel for everybody, and no rule in the way but those of bots.
async fn arm(yard: &Yard) {
    yard.run(
        "UPDATE planets SET light_fighter = 200, espionage_probe = 200, small_cargo = 200,
                metal = 100000, crystal = 100000, deuterium = 1000000,
                last_resource_update = clock_timestamp();
         INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
         UPDATE research SET computer_technology = 200, combustion_drive = 5;
         UPDATE config_parameters SET current_value = 'false'
         WHERE parameter_key = 'combat.noob_protection_enabled';
         UPDATE config_parameters SET current_value = '1000'
         WHERE parameter_key = 'fleet.max_active_per_planet';",
    )
    .await;
}

fn is_limited<T: std::fmt::Debug>(result: Result<T, FleetWriteError>) {
    assert!(
        matches!(&result, Err(FleetWriteError::RateLimited { retry_after_seconds })
            if (80_000..=86_400).contains(retry_after_seconds)),
        "{result:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn daily_and_profile_capabilities_are_explicit_and_independent_on_each_turn() {
    let yard = Yard::create().await;
    yard.bots(1, None, 5).await;
    let first = claim(&yard.database).await;
    let caps = first.capabilities;
    assert!(!caps.daily && !caps.avatar && !caps.badges);
    first.finish(None).await.unwrap();
    yard.run(
        r#"UPDATE bots SET next_turn_at = now(),
           capabilities = '{"daily":true,"badges":true,"avatar":false}'"#,
    )
    .await;
    let next = claim(&yard.database).await;
    let caps = next.capabilities;
    assert!(caps.daily && caps.badges && !caps.avatar && !caps.shop);
    next.finish(None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn daily_requires_an_active_planned_bot_and_pays_once() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    yard.run(r#"UPDATE bots SET capabilities = '{"daily":true}'"#)
        .await;
    let db = &yard.database;
    let turn = claim(db).await;
    let preview = db.bot_check_in(&turn, None).await.unwrap();
    assert_eq!(preview["enabled"], true);
    let day = preview["day"].as_str().unwrap();
    assert_eq!(
        db.daily_check_in(bot, Some(day)).await.unwrap()["enabled"],
        false
    );
    assert_eq!(
        db.bot_check_in(&turn, Some(day)).await.unwrap()["enabled"],
        false
    );
    let order = plan("daily", json!({"day":day,"universeId":turn.universe_id}));
    assert!(db.plan_bot_turn(&turn, &order).await.unwrap());
    assert_eq!(
        db.bot_check_in(&turn, Some(day)).await.unwrap()["credited"],
        true
    );
    assert_eq!(
        db.bot_check_in(&turn, Some(day)).await.unwrap()["credited"],
        false
    );
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM dark_matter_ledger WHERE kind='daily_check_in'")
            .await,
        1
    );
    db.close_bot_turn(&turn, None).await.unwrap();
    turn.finish(None).await.unwrap();
    yard.run("UPDATE bots SET next_turn_at=now();
        UPDATE universes SET game_settings = game_settings || '{\"gameplay.daily_reward_enabled\":\"false\"}'::jsonb").await;
    let turn = claim(db).await;
    assert_eq!(
        db.bot_check_in(&turn, None).await.unwrap()["enabled"],
        false
    );
    turn.finish(None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn two_workers_never_play_one_bot_at_the_same_time() {
    let yard = Yard::create().await;
    let bots = yard.bots(3, None, 5).await;
    let other = yard.db.database();
    let first = claim(&yard.database).await;
    let second = claim(&other).await;
    let third = claim(&yard.database).await;
    let held: BTreeSet<_> = [first.user_id, second.user_id, third.user_id].into();
    assert_eq!(held, bots.into_iter().collect());
    assert!(other.claim_bot_turn().await.unwrap().is_none());

    let (bot, number) = (first.user_id, first.turn);
    first.finish(None).await.unwrap();
    assert!(
        other.claim_bot_turn().await.unwrap().is_none(),
        "its next turn is later"
    );
    yard.run(&format!(
        "UPDATE bots SET next_turn_at = now() WHERE user_id = {bot}"
    ))
    .await;
    let again = claim(&other).await;
    assert_eq!((again.user_id, again.turn), (bot, number + 1));
    again.finish(None).await.unwrap();
    second.finish(None).await.unwrap();
    third.finish(Some("a fault")).await.unwrap();
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM bots WHERE failures = 1 AND last_error = 'a fault'")
            .await,
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn many_workers_at_once_give_each_bot_one_turn() {
    let yard = Yard::create().await;
    yard.bots(20, None, 5).await;
    let mut workers = Vec::new();
    for _ in 0..8 {
        let database = yard.db.database();
        workers.push(tokio::spawn(async move {
            let mut played = Vec::new();
            while let Some(turn) = database.claim_bot_turn().await.unwrap() {
                played.push(turn.user_id);
                turn.finish(None).await.unwrap();
            }
            played
        }));
    }
    let mut played = Vec::new();
    for worker in workers {
        played.extend(worker.await.unwrap());
    }
    assert_eq!(played.len(), 20);
    assert_eq!(played.iter().collect::<BTreeSet<_>>().len(), 20);
}

#[tokio::test(flavor = "multi_thread")]
async fn consecutive_interruptions_credit_only_the_turn_that_built() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, Some("miner"), 5).await[0];
    let account = bot.to_string();
    let home = yard.home(bot).await;
    let build = plan("build", json!({"building": "metal_mine"}));
    for n in 1..=2 {
        let turn = claim(&yard.database).await;
        assert!(yard.database.plan_bot_turn(&turn, &build).await.unwrap());
        if n == 2 {
            let context = yard
                .database
                .gameplay_order_context(&account, &home.planet_id.to_string())
                .await
                .unwrap()
                .unwrap();
            let order =
                quotes::building_quote(&account, &context, game_economy::Building::MetalMine)
                    .unwrap();
            yard.database
                .gameplay_enqueue_building(&order)
                .await
                .unwrap();
        }
        kill(turn);
        yard.run("UPDATE bot_turns SET created_at = now() - INTERVAL '2 minutes'")
            .await;
    }
    claim(&yard.database).await.finish(None).await.unwrap();
    assert_eq!(
        yard.text("SELECT string_agg(state, ',' ORDER BY turn) FROM bot_turns")
            .await,
        "lost,done"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_worker_is_replaced_without_doing_anything_twice() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, Some("miner"), 5).await[0];
    let account = bot.to_string();
    let home = yard.home(bot).await;

    // Killed after the order was accepted.
    let turn = claim(&yard.database).await;
    let build = plan("build", json!({"building": "metal_mine"}));
    assert!(yard.database.plan_bot_turn(&turn, &build).await.unwrap());
    let context = yard
        .database
        .gameplay_order_context(&account, &home.planet_id.to_string())
        .await
        .unwrap()
        .unwrap();
    let order =
        quotes::building_quote(&account, &context, game_economy::Building::MetalMine).unwrap();
    yard.database
        .gameplay_enqueue_building(&order)
        .await
        .unwrap();
    kill(turn);
    assert!(
        yard.database.claim_bot_turn().await.unwrap().is_none(),
        "the order of a dying worker may still arrive"
    );
    yard.run("UPDATE bot_turns SET created_at = now() - INTERVAL '2 minutes'")
        .await;
    let turn = claim(&yard.database).await;
    assert_eq!(turn.turn, 2, "the number of the cut turn is used up");
    // Killed before the order.
    let research = plan("research", json!({"research": "energy_technology"}));
    assert!(yard.database.plan_bot_turn(&turn, &research).await.unwrap());
    kill(turn);
    yard.run("UPDATE bot_turns SET created_at = now() - INTERVAL '2 minutes'")
        .await;
    let turn = claim(&yard.database).await;
    assert_eq!(turn.turn, 3);
    // A flight has the number of the turn as its key: also a late request of a
    // dead worker does not fly twice.
    arm(&yard).await;
    let person = yard.person("Target").await;
    let input = flight(1, &turn.command_id(), &home, &person, "transport");
    let first = yard.database.launch_fleet(input.clone()).await.unwrap();
    let again = yard.database.launch_fleet(input).await.unwrap();
    assert_eq!(first.mission.id, again.mission.id);
    turn.finish(None).await.unwrap();
    // What became of the cut turns is on record.
    assert_eq!(
        yard.text("SELECT string_agg(state, ' ' ORDER BY turn) FROM bot_turns")
            .await,
        "done lost"
    );
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM construction_queue").await,
        1
    );
}

async fn bot_setting(yard: &Yard, universe_id: i64, key: &str, value: &str) {
    yard.change(StaffChange::SetUniverseSetting {
        universe_id,
        key: key.to_owned(),
        value: value.to_owned(),
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn scoped_bot_switch_respects_pause_all_and_rechecks_in_flight_decisions() {
    let yard = Yard::create().await;
    yard.run(
        "INSERT INTO universes (id,name,speed,registration_open) VALUES (2,'Neighbour',1,TRUE)",
    )
    .await;
    yard.bots(1, None, 5).await;
    let db = &yard.database;
    bot_setting(&yard, 2, "bots.enabled", "false").await;
    assert_eq!(db.due_bots().await.unwrap(), 1);
    let turn = claim(db).await;
    bot_setting(&yard, 1, "bots.enabled", "false").await;
    assert!(!db
        .plan_bot_turn(&turn, &plan("build", json!({"building":"metal_mine"})))
        .await
        .unwrap());
    turn.finish(None).await.unwrap();
    yard.run("UPDATE bots SET next_turn_at=now()-INTERVAL '1 hour'")
        .await;
    assert_eq!(db.due_bots().await.unwrap(), 0);
    assert!(db.claim_bot_turn().await.unwrap().is_none());
    let (global, worlds) = db.bot_overview().await.unwrap();
    assert!(global);
    assert!(!worlds[0].enabled && !worlds[0].paused);
    assert_eq!(worlds[0].late, 0);

    bot_setting(&yard, 1, "bots.enabled", "true").await;
    let (_, worlds) = db.bot_overview().await.unwrap();
    assert!(worlds[0].enabled && !worlds[1].enabled);
    assert_eq!(worlds[0].late, 1);
    yard.pause(BotScope::All, true).await;
    assert_eq!(db.due_bots().await.unwrap(), 0);
    let (global, worlds) = db.bot_overview().await.unwrap();
    assert!(!global && worlds.iter().all(|world| !world.enabled));
    yard.pause(BotScope::All, false).await;
    assert_eq!(db.due_bots().await.unwrap(), 1);
    yard.pause(BotScope::Universe(1), true).await;
    assert_eq!(db.due_bots().await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn scoped_bot_raid_limits_apply_to_preview_and_launch() {
    let yard = Yard::create().await;
    let bots = yard.bots(3, Some("aggressive"), 5).await;
    let raider = yard.person("Raider").await;
    let first = yard.home(bots[0]).await;
    let second = yard.home(bots[1]).await;
    let third = yard.home(bots[2]).await;
    arm(&yard).await;
    let db = &yard.database;
    bot_setting(&yard, 1, "bots.attacks_on_one_player_per_day", "0").await;
    for kind in ["attack", "espionage"] {
        let input = flight(1, &format!("bot-spare-{kind}"), &first, &raider, kind);
        assert!(matches!(
            db.preview_fleet(input.clone()).await,
            Err(FleetWriteError::TargetProtected)
        ));
        assert!(matches!(
            db.launch_fleet(input).await,
            Err(FleetWriteError::TargetProtected)
        ));
    }
    yard.change(StaffChange::ResetUniverseSetting {
        universe_id: 1,
        key: "bots.attacks_on_one_player_per_day".to_owned(),
    })
    .await
    .unwrap();
    db.preview_fleet(flight(1, "bot-default", &first, &raider, "attack"))
        .await
        .unwrap();

    bot_setting(&yard, 1, "bots.raids_per_bot_per_day", "1").await;
    bot_setting(&yard, 1, "bots.raids_by_player_per_day", "2").await;
    db.launch_fleet(flight(1, "player-first", &raider, &first, "attack"))
        .await
        .unwrap();
    let repeat = flight(1, "player-repeat", &raider, &first, "attack");
    is_limited(db.preview_fleet(repeat.clone()).await);
    is_limited(db.launch_fleet(repeat).await);
    db.launch_fleet(flight(1, "player-second", &raider, &second, "attack"))
        .await
        .unwrap();
    let next = flight(1, "player-third", &raider, &third, "attack");
    is_limited(db.preview_fleet(next.clone()).await);
    is_limited(db.launch_fleet(next).await);
    bot_setting(&yard, 1, "bots.raids_by_player_per_day", "0").await;
    db.launch_fleet(flight(1, "player-unlimited", &raider, &third, "attack"))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn play_hours_stop_bot_claims_and_recheck_existing_turns() {
    let yard = Yard::create().await;
    yard.bots(1, None, 5).await;
    yard.run("UPDATE bots SET next_turn_at=now()").await;
    let turn = claim(&yard.database).await;
    yard.run(
        "UPDATE universes SET play_hours=jsonb_build_object('timeZone','UTC','windows',
              jsonb_build_array(jsonb_build_object('days',jsonb_build_array(
                 extract(isodow FROM (now() AT TIME ZONE 'UTC')::date + 3)::integer),
                 'start','00:00','end','24:00'))) WHERE id=1",
    )
    .await;
    let order = plan("build", json!({"building":"metal_mine"}));
    assert!(!yard.database.plan_bot_turn(&turn, &order).await.unwrap());
    turn.finish(None).await.unwrap();
    yard.run("UPDATE bots SET next_turn_at=now()").await;
    assert_eq!(yard.database.due_bots().await.unwrap(), 0);
    assert!(yard.database.claim_bot_turn().await.unwrap().is_none());
    yard.run("UPDATE universes SET play_hours=NULL WHERE id=1")
        .await;
    assert_eq!(yard.database.due_bots().await.unwrap(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_stops_bots_at_their_next_decision() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    let wait = plan("build", json!({"building": "metal_mine"}));
    for scope in [BotScope::All, BotScope::Universe(1), BotScope::One(bot)] {
        yard.run("UPDATE bots SET next_turn_at = now()").await;
        // Its turn has begun already, but it has decided nothing yet.
        let turn = claim(&yard.database).await;
        let pausing = async { yard.pause(scope, true).await };
        if scope == BotScope::One(bot) {
            // The switch is the row that the turn holds, so it waits for the turn.
            let finish = async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                turn.finish(None).await.unwrap();
            };
            tokio::join!(pausing, finish);
        } else {
            pausing.await;
            assert!(
                !yard.database.plan_bot_turn(&turn, &wait).await.unwrap(),
                "{scope:?}"
            );
            turn.finish(None).await.unwrap();
        }
        yard.run("UPDATE bots SET next_turn_at = now()").await;
        assert!(
            yard.database.claim_bot_turn().await.unwrap().is_none(),
            "{scope:?}"
        );
        assert_eq!(yard.database.due_bots().await.unwrap(), 0);
        yard.pause(scope, false).await;
        claim(&yard.database).await.finish(None).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_is_marked_and_can_do_nothing_but_play() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    let name = yard
        .text(&format!("SELECT username FROM users WHERE id = {bot}"))
        .await;
    assert!(name.ends_with(" [BOT]"), "{name}");
    // The mark cannot get lost, and nobody else can have it.
    let owner = &yard.client;
    for statement in [
        format!("UPDATE users SET username = 'Somebody' WHERE id = {bot}"),
        format!("UPDATE users SET is_bot = FALSE WHERE id = {bot}"),
        "UPDATE users SET username = 'Fake [BOT]' WHERE username = 'Keeper'".to_string(),
    ] {
        let error = owner.batch_execute(&statement).await.unwrap_err();
        assert_eq!(
            error.as_db_error().and_then(|error| error.constraint()),
            Some("users_bot_mark"),
            "{statement}"
        );
    }

    // No password fits, and there is no session without one either.
    let hash = yard
        .text(&format!("SELECT password_hash FROM users WHERE id = {bot}"))
        .await;
    assert!(!hash.starts_with("$argon2"), "{hash}");
    let session = platform_auth::generate_secure_id();
    let signed_in = yard
        .database
        .create_auth_session(AuthSessionCreateInput {
            account_id: bot.to_string(),
            session_id: session.clone(),
            family_id: platform_auth::generate_secure_id(),
            refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: None,
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: vec![1; 32],
        })
        .await;
    assert!(signed_in.is_err());

    let sent = yard
        .database
        .send_player_message(
            bot,
            &MessageSendInput {
                command_id: "bot-message-1",
                recipient: "Keeper",
                subject: "Hello",
                body: "Hello",
            },
        )
        .await;
    assert!(sent.is_err(), "{sent:?}");
    let channel = yard
        .number("SELECT MIN(id)::BIGINT FROM chat_channels")
        .await as i32;
    assert!(yard
        .database
        .send_chat_line(bot, channel, "bot-chat-1", "Hello")
        .await
        .is_err());

    // An alliance of a person, by either way in.
    let founder = yard.person("Founder").await;
    yard.run(&format!(
        "INSERT INTO alliances (name, tag, founder_id) VALUES ('People', 'PPL', {0});
         INSERT INTO alliance_members (alliance_id, user_id, rank)
         SELECT id, {0}, 'founder' FROM alliances",
        founder.id
    ))
    .await;
    for statement in [
        "INSERT INTO alliance_members (alliance_id, user_id, rank)
         SELECT id, $1, 'member' FROM alliances",
        "INSERT INTO staff_role_grants (user_id, role_id, reason)
         SELECT $1, id, 'test' FROM roles WHERE name = 'superadmin'",
    ] {
        let error = owner.execute(statement, &[&bot]).await.unwrap_err();
        assert_eq!(
            error.as_db_error().and_then(|error| error.constraint()),
            Some("no_bots"),
            "{statement}: {error:?}"
        );
    }

    // Mail for it goes nowhere, and what caused the mail goes on.
    let count = "SELECT COUNT(*) FROM communication_outbox";
    let before = yard.number(count).await;
    let key = CommunicationEvidenceKey::new(vec![7; 32]).unwrap();
    let mails = async |account: &str| {
        let address = yard
            .text(&format!("SELECT email FROM users WHERE {account}"))
            .await;
        yard.database
            .request_password_reset(&address, &reset_seed(), &key)
            .await
            .unwrap();
        yard.number(count).await
    };
    assert_eq!(mails("username = 'Keeper'").await, before + 1, "a person");
    assert_eq!(mails("is_bot").await, before + 1, "a bot");
    assert_eq!(
        yard.number(&format!(
            "SELECT COUNT(*) FROM communication_outbox WHERE user_id = {bot}"
        ))
        .await,
        0
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn raids_between_people_and_bots_have_limits() {
    let yard = Yard::create().await;
    let bots = yard.bots(5, Some("aggressive"), 5).await;
    let (victim, raider) = (yard.person("Victim").await, yard.person("Raider").await);
    arm(&yard).await;
    let mut homes = Vec::new();
    for bot in &bots {
        homes.push(yard.home(*bot).await);
    }
    let database = &yard.database;

    // All bots at the same time: three get through, whoever is first.
    let mut raids = Vec::new();
    for home in &homes {
        let (database, input) = (
            database.clone(),
            flight(1, &format!("raid-{}", home.id), home, &victim, "attack"),
        );
        raids.push(tokio::spawn(
            async move { database.launch_fleet(input).await },
        ));
    }
    let mut accepted = 0;
    for raid in raids {
        match raid.await.unwrap() {
            Ok(_) => accepted += 1,
            Err(FleetWriteError::RateLimited { .. }) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    assert_eq!(accepted, 3);
    // One bot attacks the same player once a day, whatever the setting is.
    yard.run(
        "UPDATE config_parameters SET current_value = '100'
         WHERE parameter_key = 'bots.attacks_on_one_player_per_day'",
    )
    .await;
    let mut second = 0;
    for home in &homes {
        let input = flight(1, &format!("again-{}", home.id), home, &victim, "attack");
        match database.launch_fleet(input).await {
            Ok(_) => second += 1,
            Err(FleetWriteError::RateLimited { .. }) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    assert_eq!(second, 2, "those that had not attacked yet");
    // Launch times are rounded to the second, so one can lie a moment ahead.
    // Nobody waits longer than the day for it.
    yard.run(
        "BEGIN; SET LOCAL session_replication_role = replica;
         UPDATE fleets SET departed_at = clock_timestamp() + INTERVAL '3 seconds'; COMMIT;",
    )
    .await;
    // The preview says the same as the launch.
    is_limited(
        database
            .preview_fleet(flight(1, "look", &homes[0], &victim, "attack"))
            .await,
    );
    // Zero: bots leave people alone. They may still fight each other.
    yard.run(
        "UPDATE config_parameters SET current_value = '0'
         WHERE parameter_key = 'bots.attacks_on_one_player_per_day'",
    )
    .await;
    let refused = database
        .launch_fleet(flight(1, "spare", &homes[0], &raider, "attack"))
        .await;
    assert!(
        matches!(refused, Err(FleetWriteError::TargetProtected)),
        "{refused:?}"
    );
    database
        .launch_fleet(flight(1, "rival", &homes[0], &homes[1], "attack"))
        .await
        .unwrap();

    // The other way: three raids on one bot, and as many on all as staff allow.
    for raid in 0..3 {
        let input = flight(1, &format!("farm-{raid}"), &raider, &homes[0], "attack");
        database.launch_fleet(input).await.unwrap();
    }
    is_limited(
        database
            .launch_fleet(flight(1, "farm-4", &raider, &homes[0], "attack"))
            .await,
    );
    yard.run(
        "UPDATE config_parameters SET current_value = '4'
         WHERE parameter_key = 'bots.raids_by_player_per_day'",
    )
    .await;
    database
        .launch_fleet(flight(1, "farm-5", &raider, &homes[1], "attack"))
        .await
        .unwrap();
    is_limited(
        database
            .launch_fleet(flight(1, "farm-6", &raider, &homes[2], "attack"))
            .await,
    );
    // Between people nothing has changed.
    for raid in 0..5 {
        let input = flight(1, &format!("war-{raid}"), &raider, &victim, "attack");
        database.launch_fleet(input).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_respects_the_protection_of_new_players() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, Some("aggressive"), 9).await[0];
    let victim = yard.person("Novice").await;
    arm(&yard).await;
    yard.run(&format!(
        "UPDATE config_parameters SET current_value = 'true'
         WHERE parameter_key = 'combat.noob_protection_enabled';
         UPDATE player_scores SET total_score = 1000000 WHERE user_id = {bot};"
    ))
    .await;
    let home = yard.home(bot).await;
    let refused = yard
        .database
        .launch_fleet(flight(1, "novice", &home, &victim, "attack"))
        .await;
    assert!(
        matches!(refused, Err(FleetWriteError::TargetProtected)),
        "{refused:?}"
    );
    yard.run(&format!(
        "UPDATE config_parameters SET current_value = 'false'
         WHERE parameter_key = 'combat.noob_protection_enabled';
         UPDATE users SET vacation_mode = TRUE, vacation_started_at = now()
         WHERE id = {}",
        victim.id
    ))
    .await;
    assert!(yard
        .database
        .launch_fleet(flight(1, "holiday", &home, &victim, "attack"))
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_passes_between_people_and_bots_is_on_record() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    let (person, other) = (yard.person("Friend").await, yard.person("Other").await);
    arm(&yard).await;
    let home = yard.home(bot).await;
    for (command, to) in [("gift", &home), ("between", &other)] {
        let mut input = flight(1, command, &person, to, "transport");
        input.ships = [("small_cargo".to_string(), 1)].into();
        input.cargo_metal = 700;
        yard.database.launch_fleet(input).await.unwrap();
    }
    yard.run(&format!(
        "INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy,
                                     planet_system, planet_position, rounds, winner,
                                     attacker_losses, defender_losses, loot_crystal)
         VALUES (1, {0}, {1}, 1, 1, 1, '[]', 'attacker', '{{}}', '{{}}', 55),
                (1, {0}, {2}, 1, 1, 1, '[]', 'attacker', '{{}}', '{{}}', 66)",
        person.id, bot, other.id
    ))
    .await;
    let flows = yard
        .client
        .query(
            "SELECT player_id, bot_id, to_player, kind, metal::BIGINT, crystal::BIGINT
             FROM bot_resource_flows ORDER BY kind",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.get::<_, i32>(0),
                row.get::<_, i32>(1),
                row.get::<_, bool>(2),
                row.get::<_, String>(3),
                row.get::<_, i64>(4),
                row.get::<_, i64>(5),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        flows,
        [
            (person.id, bot, true, "loot".to_string(), 0, 55),
            (person.id, bot, false, "transport".to_string(), 700, 0),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sole_admin_can_request_and_explicitly_approve_bot_removal() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    assert_eq!(
        yard.number("SELECT COUNT(DISTINCT user_id) FROM staff_role_grants")
            .await,
        1
    );
    yard.change(StaffChange::RemoveBots {
        scope: BotScope::One(bot),
    })
    .await
    .unwrap();
    let turn = claim(&yard.database).await;
    assert!(yard.database.remove_bot_step(&turn).await.unwrap());
    turn.finish(None).await.unwrap();

    let jobs = || yard.database.claim_privacy_jobs("remover", None, 10, 60);
    assert!(jobs().await.unwrap().is_empty());
    let (shown, total) = yard
        .database
        .waiting_bot_removals(Some(&[1]), yard.staff_id)
        .await
        .unwrap();
    assert_eq!((shown.len(), total), (1, 1));
    let request = &shown[0];
    let decisions = yard
        .database
        .approve_bot_removals(
            Some(&[1]),
            yard.staff_id,
            "bots_not_needed",
            &[(request.request_id, request.version)],
        )
        .await
        .unwrap();
    assert!(matches!(decisions.as_slice(), [(id, Ok(()))] if *id == request.request_id));
    assert_eq!(jobs().await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn bot_names_preserve_positions_and_only_change_owned_planets() {
    let yard = Yard::create().await;
    let other = yard.person("Visitor").await;
    let settings = NewBots {
        usernames: vec!["Nova-7".into(), String::new(), "Sky_9".into()],
        exact_usernames: true,
        planet_names: vec!["Aurora".into(), String::new(), "Soleil".into()],
        stagger_hours: 0,
        personality: None,
        difficulty: 4,
        active_from_hour: 0,
        active_hours: 24,
        capabilities: None,
        actions_per_hour: 3,
        show_badge: true,
    };
    let made = yard
        .change(StaffChange::CreateBots {
            universe_id: 1,
            count: 4,
            settings: settings.clone(),
        })
        .await
        .unwrap();
    let rows = made["bots"].as_array().unwrap();
    assert_eq!(rows[0]["username"], "Nova-7 [BOT]");
    assert_eq!(rows[2]["username"], "Sky_9 [BOT]");
    assert_eq!(rows[0]["planetName"], "Aurora");
    assert_eq!(rows[2]["planetName"], "Soleil");
    for row in [&rows[1], &rows[3]] {
        assert!(row["username"].as_str().unwrap().ends_with(" [BOT]"));
        assert!(!row["planetName"].as_str().unwrap().is_empty());
    }
    let user_id = rows[0]["id"].as_i64().unwrap() as i32;
    let home = yard
        .number(&format!(
            "SELECT id::bigint FROM planets WHERE user_id={user_id}"
        ))
        .await as i32;
    let configure = |username: &str, planet, name: &str| StaffChange::ConfigureBot {
        user_id,
        change: BotChange {
            username: Some(username.to_owned()),
            planet_names: vec![(planet, name.to_owned())],
            show_badge: Some(false),
            ..BotChange::default()
        },
    };
    assert!(matches!(
        yard.change(configure("Luna", other.planet_id, "Wrong"))
            .await,
        Err(StaffError::NotFound)
    ));
    assert!(matches!(
        yard.change(configure("sky_9", home, "Wrong")).await,
        Err(StaffError::Conflict("username_taken"))
    ));
    assert!(matches!(
        yard.change(configure("SuperAdmin", home, "Wrong")).await,
        Err(StaffError::Invalid("username"))
    ));
    assert!(matches!(
        yard.change(configure("Luna", home, "https://example.test"))
            .await,
        Err(StaffError::Invalid("planet_names"))
    ));
    assert_eq!(
        yard.text(&format!("SELECT username FROM users WHERE id={user_id}"))
            .await,
        "Nova-7 [BOT]"
    );
    assert_eq!(
        yard.text(&format!("SELECT name FROM planets WHERE id={home}"))
            .await,
        "Aurora"
    );
    let changed = yard
        .change(configure("Luna", home, "  Lune  "))
        .await
        .unwrap();
    assert_eq!(changed["username"], "Luna");
    assert_eq!(changed["planetNames"], json!([{"id":home,"name":"Lune"}]));
    let random = yard.change(configure("", home, "")).await.unwrap();
    assert_ne!(random["username"], "Luna");
    assert_ne!(random["planetNames"][0]["name"], "Lune");
    assert!(matches!(
        yard.change(StaffChange::CreateBots {
            universe_id: 1,
            count: 1,
            settings: NewBots {
                usernames: vec!["visitor".into()],
                planet_names: vec![],
                ..settings
            }
        })
        .await,
        Err(StaffError::Conflict("username_taken"))
    ));
    assert_eq!(yard.number("SELECT count(*) FROM bots").await, 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_make_change_and_remove_bots() {
    let yard = Yard::create().await;
    let settings = |personality: Option<&str>, difficulty| NewBots {
        usernames: vec![],
        exact_usernames: false,
        planet_names: vec![],
        stagger_hours: 0,
        personality: personality.map(str::to_string),
        difficulty,
        active_from_hour: 8,
        active_hours: 10,
        capabilities: None,
        actions_per_hour: 4,
        show_badge: true,
    };
    for (count, settings, field) in [
        (0, settings(None, 5), "count"),
        (
            1,
            NewBots {
                stagger_hours: 24,
                ..settings(None, 5)
            },
            "stagger_hours",
        ),
        (
            1,
            NewBots {
                usernames: vec!["Gem".into(), "Ray".into()],
                ..settings(None, 5)
            },
            "usernames",
        ),
        (
            2,
            NewBots {
                usernames: vec!["Gem".into(), "gem".into()],
                ..settings(None, 5)
            },
            "usernames",
        ),
        (
            1,
            NewBots {
                usernames: vec!["<Admin>".into()],
                ..settings(None, 5)
            },
            "usernames",
        ),
        (51, settings(None, 5), "count"),
        (1, settings(Some("angry"), 5), "personality"),
        (1, settings(None, 11), "difficulty"),
    ] {
        let refused = yard
            .change(StaffChange::CreateBots {
                universe_id: 1,
                count,
                settings,
            })
            .await;
        assert!(
            matches!(&refused, Err(StaffError::Invalid(name)) if *name == field),
            "{refused:?}"
        );
    }
    assert_eq!(yard.number("SELECT COUNT(*) FROM bots").await, 0);

    let made = yard
        .change(StaffChange::CreateBots {
            universe_id: 1,
            count: 12,
            settings: NewBots {
                usernames: vec!["NightFox".into(), "Sora_2".into()],
                stagger_hours: 5,
                ..settings(None, 5)
            },
        })
        .await
        .unwrap();
    assert_eq!(made["bots"].as_array().unwrap().len(), 12);
    assert_eq!(
        yard.number(
            "SELECT COUNT(*) FROM bots WHERE next_turn_at <= created_at + INTERVAL '30 seconds'"
        )
        .await,
        12
    );
    assert!(made["bots"][0]["username"]
        .as_str()
        .unwrap()
        .starts_with("NightFox"));
    assert!(made["bots"]
        .as_array()
        .unwrap()
        .iter()
        .all(|bot| !bot["username"].as_str().unwrap().contains('-')));
    let auto: std::collections::HashSet<_> = made["bots"]
        .as_array()
        .unwrap()
        .iter()
        .skip(2)
        .map(|row| {
            row["username"]
                .as_str()
                .unwrap()
                .trim_end_matches(" [BOT]")
                .trim_end_matches(|c: char| c.is_ascii_digit())
        })
        .collect();
    assert_eq!(auto.len(), 10);
    assert_eq!(made["bots"][1]["activeFromHour"], 13);
    assert_eq!(made["bots"][4]["activeFromHour"], 4);
    assert_eq!(yard.number("SELECT COUNT(DISTINCT username) FROM users WHERE is_bot AND RIGHT(username,6)=' [BOT]'").await, 12);
    assert_eq!(
        yard.number("SELECT COUNT(DISTINCT personality) FROM bots")
            .await,
        6
    );
    assert_eq!(
        yard.number(
            "SELECT COUNT(*) FROM planets JOIN bots USING (user_id)
             JOIN player_scores USING (user_id)"
        )
        .await,
        12,
        "each has what a new player has"
    );
    let bot = made["bots"][0]["id"].as_i64().unwrap() as i32;
    yard.change(StaffChange::ConfigureBot {
        user_id: bot,
        change: BotChange {
            difficulty: Some(9),
            show_badge: Some(false),
            ..BotChange::default()
        },
    })
    .await
    .unwrap();
    let bots = yard
        .database
        .list_bots(Some(1), None, 0, 100)
        .await
        .unwrap();
    assert_eq!(bots.len(), 12);
    let changed = bots.iter().find(|row| row.user_id == bot).unwrap();
    assert_eq!((changed.difficulty, changed.active_hours), (9, 10));
    assert!(!changed.show_badge);
    assert_eq!(
        changed.username,
        made["bots"][0]["username"]
            .as_str()
            .unwrap()
            .trim_end_matches(" [BOT]")
    );
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM users WHERE is_bot AND NOT show_bot_badge")
            .await,
        1
    );
    yard.change(StaffChange::ConfigureBot {
        user_id: bot,
        change: BotChange {
            show_badge: Some(true),
            ..BotChange::default()
        },
    })
    .await
    .unwrap();
    assert_eq!(
        yard.text(&format!("SELECT username FROM users WHERE id = {bot}"))
            .await,
        made["bots"][0]["username"]
    );
    // A person is no bot.
    let refused = yard
        .change(StaffChange::RemoveBots {
            scope: BotScope::One(1),
        })
        .await;
    assert!(matches!(refused, Err(StaffError::NotFound)), "{refused:?}");

    // One of them has a fleet under way: it comes home before the account goes.
    arm(&yard).await;
    let person = yard.person("Neighbour").await;
    let home = yard.home(bot).await;
    yard.database
        .launch_fleet(flight(1, "last-flight", &home, &person, "transport"))
        .await
        .unwrap();
    yard.change(StaffChange::RemoveBots {
        scope: BotScope::Universe(1),
    })
    .await
    .unwrap();
    for _ in 0..12 {
        let turn = claim(&yard.database).await;
        assert!(turn.removing);
        let gone = yard.database.remove_bot_step(&turn).await.unwrap();
        assert_eq!(gone, turn.user_id != bot);
        turn.finish(None).await.unwrap();
    }
    assert!(yard.database.claim_bot_turn().await.unwrap().is_none());
    yard.pass(100_000).await;
    yard.tick().await;
    let turn = claim(&yard.database).await;
    assert_eq!(turn.user_id, bot);
    assert!(yard.database.remove_bot_step(&turn).await.unwrap());
    turn.finish(None).await.unwrap();
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM bots WHERE state = 'removed'")
            .await,
        12
    );
    assert_eq!(
        yard.number(
            "SELECT COUNT(*) FROM fleets JOIN bots USING (user_id)
             WHERE status IN ('outbound', 'holding', 'returning')"
        )
        .await,
        0
    );
    // From here it is the deletion of an account. No person is behind a bot, so
    // one admin approves all of them at once, and none twice.
    let waiting = || {
        yard.database
            .waiting_bot_removals(Some(&[1]), yard.staff_id)
    };
    let (shown, total) = waiting().await.unwrap();
    assert_eq!((shown.len(), total), (12, 12));
    let shown: Vec<_> = shown
        .iter()
        .map(|removal| (removal.request_id, removal.version))
        .collect();
    let approve = || {
        yard.database
            .approve_bot_removals(Some(&[1]), yard.staff_id, "bot_removed", &shown)
    };
    let approved = |answers: Vec<(i32, Result<(), _>)>| {
        answers.iter().filter(|(_, answer)| answer.is_ok()).count()
    };
    assert_eq!(approved(approve().await.unwrap()), 12);
    assert_eq!(approved(approve().await.unwrap()), 0);
    assert_eq!(waiting().await.unwrap().1, 0);
    let jobs = yard
        .database
        .claim_privacy_jobs("remover", None, 100, 60)
        .await
        .unwrap();
    let key = CommunicationEvidenceKey::new(vec![9; 32]).unwrap();
    for job in &jobs {
        yard.database
            .complete_privacy_erasure_job(job.id, "remover", &key)
            .await
            .unwrap();
    }
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM users WHERE is_bot AND privacy_erased_at IS NOT NULL")
            .await,
        12
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn bots_survive_a_merge_of_universes() {
    const ADMIN: UniverseActor = UniverseActor {
        user_id: 1,
        universe_id: Some(1),
    };
    let yard = Yard::create().await;
    let mut ids = Vec::new();
    for name in ["Old", "New"] {
        let id = yard
            .database
            .create_universe(
                platform_db::UniverseCreateInput {
                    name: name.to_string(),
                    speed: 1,
                    registration_open: true,
                    seed: Some(42),
                },
                ADMIN,
            )
            .await
            .unwrap()
            .id;
        state(
            &yard.database,
            id,
            game_universe::UniverseState::Online,
            ADMIN,
        )
        .await;
        yard.change(StaffChange::CreateBots {
            universe_id: id,
            count: 5,
            settings: NewBots {
                usernames: vec![],
                exact_usernames: false,
                planet_names: vec![],
                stagger_hours: 0,
                personality: None,
                difficulty: 5,
                active_from_hour: 0,
                active_hours: 24,
                capabilities: None,
                actions_per_hour: 6,
                show_badge: true,
            },
        })
        .await
        .unwrap();
        ids.push(id);
    }
    let bot = yard.number(&format!(
        "SELECT MIN(user_id)::BIGINT FROM bots JOIN users ON id = user_id WHERE universe_id = {}", ids[0])).await as i32;
    yard.run("UPDATE bots SET next_turn_at = now()").await;
    yard.run(&format!(
        "UPDATE bots SET next_turn_at = now() - INTERVAL '1 minute' WHERE user_id = {bot}"
    ))
    .await;
    let turn = claim(&yard.database).await;
    assert_eq!((turn.user_id, turn.universe_id), (bot, ids[0]));
    let wait = plan("build", json!({"building": "metal_mine"}));
    assert!(yard.database.plan_bot_turn(&turn, &wait).await.unwrap());
    yard.database
        .close_bot_turn(&turn, Some("no"))
        .await
        .unwrap();
    turn.finish(None).await.unwrap();

    for id in &ids {
        state(
            &yard.database,
            *id,
            game_universe::UniverseState::Maintenance,
            ADMIN,
        )
        .await;
    }
    yard.run("UPDATE bots SET next_turn_at = now()").await;
    assert!(
        yard.database.claim_bot_turn().await.unwrap().is_none(),
        "bots rest while a universe is closed"
    );
    let plan = yard
        .database
        .plan_universe_merge(ids[0], ids[1])
        .await
        .unwrap();
    yard.database
        .merge_universes(ids[0], ids[1], &plan.digest, ADMIN)
        .await
        .unwrap();
    state(
        &yard.database,
        ids[1],
        game_universe::UniverseState::Online,
        ADMIN,
    )
    .await;
    let bots = yard
        .database
        .list_bots(Some(ids[1]), Some("active"), 0, 100)
        .await
        .unwrap();
    assert_eq!(bots.len(), 10);
    assert!(bots.iter().all(|bot| bot.username.ends_with(" [BOT]")));
    let mut played = BTreeSet::new();
    while let Some(turn) = yard.database.claim_bot_turn().await.unwrap() {
        assert_eq!(turn.universe_id, ids[1]);
        assert_eq!(turn.turn, if turn.user_id == bot { 2 } else { 1 });
        played.insert(turn.user_id);
        turn.finish(None).await.unwrap();
    }
    assert_eq!(played.len(), 10);
}

async fn state(
    database: &Database,
    id: i64,
    next: game_universe::UniverseState,
    actor: UniverseActor,
) {
    let notice = game_universe::LocalizedText::new();
    database
        .change_universe(
            id,
            platform_db::UniverseChange::State { next, notice },
            actor,
        )
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn bots_are_not_ranked_and_buy_nothing() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    let person = yard.person("Person").await.id;
    let step = include_str!("../../../database/sql/steps/244_bots_beside_rankings_and_shop.sql");
    yard.run(step).await;
    let ranked = |id: i32| {
        yard.number_of(format!(
            "SELECT COUNT(*) FROM ranked_accounts WHERE user_id = {id}"
        ))
    };
    assert_eq!((ranked(bot).await, ranked(person).await), (0, 1));

    let order = |id: i32| {
        format!(
            "INSERT INTO payment_orders (reference, universe_id, shard_id, user_id, command_id,
                    pack_code, dark_matter, amount_minor, currency, provider, mode, record, country)
             VALUES ('order-{id}', 1, 'local', {id}, 'order-{id}-xx', 'dm-500', 500, 299, 'USD',
                    'stripe', 'test', '{{}}', 'PT')"
        )
    };
    let purchase = |id: i32| {
        format!(
            "INSERT INTO premium_purchases (user_id, command_id, item_code, recipient_id, item, price)
             VALUES ({id}, 'buy-{id}-xxx', 'booster-research', NULL, '{{}}', 5)"
        )
    };
    let gift = |from: i32, to: i32| {
        format!(
            "INSERT INTO premium_gifts (purchase_id, sender_id, recipient_id, expires_at)
             SELECT id, {from}, {to}, now() + INTERVAL '1 day' FROM premium_purchases
             WHERE user_id = {person}"
        )
    };
    yard.run(&order(person)).await;
    yard.run(&purchase(person)).await;
    for statement in [order(bot), purchase(bot), gift(bot, person)] {
        let error = yard.client.batch_execute(&statement).await.unwrap_err();
        assert_eq!(
            error.as_db_error().and_then(|error| error.constraint()),
            Some("no_bots"),
            "{statement}: {error:?}"
        );
    }
    yard.run(&gift(person, bot)).await;

    // What a bot owns came through the ledger, like that of a person.
    assert_eq!(
        yard.number(
            "SELECT COUNT(*) FROM users WHERE dark_matter <> COALESCE(
                (SELECT SUM(amount) FROM dark_matter_ledger WHERE user_id = users.id), 0)"
        )
        .await,
        0
    );
    assert!(
        yard.number_of(format!(
            "SELECT dark_matter::BIGINT FROM users WHERE id = {bot}"
        ))
        .await
            > 0
    );
}

/// BOT-009: a rule never acts against a bot, and what people gain from bots is
/// still seen.
#[tokio::test(flavor = "multi_thread")]
async fn rules_leave_bots_alone_but_see_people_who_live_on_them() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, Some("trader"), 5).await[0];
    let bot = yard.home(bot).await;
    let person = yard.person("Eater").await;
    // The bot gives three times what it gets.
    let trade = |seller: &Person, buyer: &Person| {
        format!(
            "INSERT INTO market_listings (universe_id, seller_id, planet_id, command_id,
                    offered_resource, offered_amount, wanted_resource, wanted_amount, fee_amount,
                    fuel_reserved, small_cargo, large_cargo, status, created_at, expires_at,
                    ended_at, buyer_id, accepted_at, price_milli)
             SELECT 1, {}, {}, 'c' || i || random(), 'metal', 30000, 'crystal', 5000, 0, 1, 1, 0,
                    'completed', now(), now() + INTERVAL '1 day', now(), {}, now(), 1000
             FROM generate_series(1, 5) AS i",
            seller.id, seller.planet_id, buyer.id
        )
    };
    yard.run(&trade(&bot, &person)).await;
    yard.database.antiabuse_pass().await.unwrap();
    let found = "SELECT COALESCE(string_agg(user_id || ' ' || other_id || ' '
                    || COALESCE(evidence->>'fromBot', 'false'), ', '), '')
                 FROM antiabuse_findings";
    assert_eq!(
        yard.text(found).await,
        format!("{} {} true", person.id, bot.id)
    );
    // The bots reckon with the prices of the rule, and never give more than they
    // get by them (`decisions.rs`), so by themselves they make no such trade.
    assert_eq!(
        adapter_provider_bot::WORTH,
        game_marketplace::Resource::ALL.map(game_marketplace::Resource::unit_value)
    );
    // Only a note: a bot that trades badly is our own mistake.
    let weight = "SELECT severity || ' ' || action || ' ' || is_strong || ' '
                    || (case_id IS NULL) || ' ' || (SELECT COUNT(*) FROM moderation_cases)
             FROM antiabuse_findings";
    assert_eq!(yard.text(weight).await, "1 note false true 0");

    // The other way round it is about the one who loses, and also only a note.
    yard.run("DELETE FROM antiabuse_findings; DELETE FROM market_listings")
        .await;
    yard.run(&trade(&person, &bot)).await;
    yard.database.antiabuse_pass().await.unwrap();
    assert_eq!(
        yard.text(found).await,
        format!("{} {} false", person.id, bot.id)
    );
    assert_eq!(yard.text(weight).await, "1 note false true 0");

    let ban = RuleBan {
        user_id: bot.id,
        rule_key: "automation",
        rule_version: 0,
        reason: "Clockwork",
        evidence: json!({}),
        ends_at_unix: None,
    };
    let refused = yard.database.ban_for_rule(&ban).await;
    assert!(
        matches!(refused, Err(StaffError::Conflict("account_is_a_bot"))),
        "{refused:?}"
    );
}

/// Missiles count as raids, in both directions, together with fleets.
#[tokio::test(flavor = "multi_thread")]
async fn missiles_count_towards_the_limits_on_raids() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, Some("aggressive"), 5).await[0];
    let raider = yard.person("Raider").await;
    arm(&yard).await;
    yard.run(
        "UPDATE planets SET missile_silo = 10, interplanetary_missile = 50;
         UPDATE research SET impulse_drive = 100;",
    )
    .await;
    // Side by side, so that everything is in range.
    yard.run(&format!(
        "UPDATE planets SET galaxy = 1, system = 100 + (user_id = {bot})::INTEGER, position = 7
         WHERE user_id IN ({bot}, {})",
        raider.id
    ))
    .await;
    let (bot, raider) = (yard.home(bot).await, yard.home(raider.id).await);
    let salvo = |command: &str, from: &Person, to: &Person| MissileLaunchInput {
        user_id: from.id.to_string(),
        universe_id: 1,
        command_id: command.to_string(),
        origin_planet_id: from.planet_id.to_string(),
        target_galaxy: to.place.0,
        target_system: to.place.1,
        target_position: to.place.2,
        missiles: 1,
        primary_target: None,
    };
    let database = &yard.database;

    // Two salvos and a fleet are the three raids on one bot.
    for command in ["salvo-1", "salvo-2"] {
        database
            .launch_missiles(salvo(command, &raider, &bot))
            .await
            .unwrap();
    }
    database
        .launch_fleet(flight(1, "fleet-1", &raider, &bot, "attack"))
        .await
        .unwrap();
    for refused in [
        database
            .launch_missiles(salvo("salvo-3", &raider, &bot))
            .await
            .map(|_| ()),
        database
            .preview_missiles(salvo("salvo-3", &raider, &bot))
            .await
            .map(|_| ()),
        database
            .launch_fleet(flight(1, "fleet-2", &raider, &bot, "attack"))
            .await
            .map(|_| ()),
    ] {
        assert!(
            matches!(refused, Err(FleetWriteError::RateLimited { .. })),
            "{refused:?}"
        );
    }
    // The answer to a repeated order is still the first one.
    assert!(
        database
            .launch_missiles(salvo("salvo-1", &raider, &bot))
            .await
            .unwrap()
            .idempotent_replay
    );

    // A bot attacks the same player once a day, whichever way.
    database
        .launch_missiles(salvo("bot-salvo-1", &bot, &raider))
        .await
        .unwrap();
    is_limited(
        database
            .launch_fleet(flight(1, "bot-fleet-1", &bot, &raider, "attack"))
            .await,
    );
    let again = database
        .launch_missiles(salvo("bot-salvo-2", &bot, &raider))
        .await;
    assert!(
        matches!(again, Err(FleetWriteError::RateLimited { .. })),
        "{again:?}"
    );
}

/// A database with players from before this step.
#[tokio::test(flavor = "multi_thread")]
async fn the_step_works_on_a_database_with_players() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(186).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash)
             VALUES ('Veteran', 'v@example.test', 'x')",
        )
        .await
        .unwrap();
    db.migrate().await;
    client
        .batch_execute("UPDATE users SET last_login = now()")
        .await
        .unwrap();
    let bots: i64 = client
        .query_one("SELECT COUNT(*) FROM users WHERE is_bot", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(bots, 0);
}
