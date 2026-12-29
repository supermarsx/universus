//! Registration, flights and the workers obey the settings of a universe.

use std::collections::BTreeMap;

use game_universe::{LocalizedText, UniverseState};
use platform_db::{
    AccountCreateError, AccountCreateInput, Database, FleetLaunchInput, FleetSourceKind,
    RegistrationUniverseError, UniverseActor, UniverseChange,
};
use platform_testkit::TestDatabase;

async fn change(database: &Database, change: UniverseChange) {
    let actor = UniverseActor {
        user_id: 7,
        universe_id: Some(1),
    };
    database.change_universe(1, change, actor).await.unwrap();
}

fn state(next: UniverseState) -> UniverseChange {
    UniverseChange::State {
        next,
        notice: LocalizedText::new(),
    }
}

fn account(name: &str) -> AccountCreateInput {
    AccountCreateInput {
        username: name.to_string(),
        email: format!("{name}@example.test"),
        password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
    }
}

fn launch(user_id: &str, planet_id: i32, command: &str) -> FleetLaunchInput {
    FleetLaunchInput {
        user_id: user_id.to_string(),
        universe_id: 1,
        command_id: command.to_string(),
        mission_type: "transport".to_string(),
        source_kind: FleetSourceKind::Planet,
        origin_planet_id: planet_id.to_string(),
        origin_moon_id: None,
        target_kind: "planet".to_string(),
        target_galaxy: 1,
        target_system: 1,
        target_position: 2,
        acs_group_id: None,
        ships: BTreeMap::from([("small_cargo".to_string(), 1)]),
        cargo_metal: 0,
        cargo_crystal: 0,
        cargo_deuterium: 0,
        speed_percent: 100,
        hold_seconds: 0,
    }
}

#[tokio::test]
async fn uni_005_a_closed_universe_refuses_a_sign_up() {
    let db = TestDatabase::create().await;
    let database = db.database();
    change(&database, UniverseChange::Registration(false)).await;
    let refused = database
        .register_account_with_starting_state(account("Late"))
        .await;
    assert!(
        matches!(
            refused,
            Err(AccountCreateError::RegistrationRefused(
                RegistrationUniverseError::NoneOpen
            ))
        ),
        "{refused:?}"
    );
    change(&database, UniverseChange::Registration(true)).await;
    change(&database, state(UniverseState::Maintenance)).await;
    let refused = database
        .register_account_with_starting_state(account("Late"))
        .await;
    assert!(
        matches!(refused, Err(AccountCreateError::RegistrationRefused(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn uni_006_due_events_wait_for_the_end_of_maintenance() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let ada = database
        .register_account_with_starting_state(account("Ada"))
        .await
        .unwrap()
        .id;
    let bertil = database
        .register_account_with_starting_state(account("Bertil"))
        .await
        .unwrap()
        .id;
    let planet = |user: &str| {
        let user = user.parse::<i32>().unwrap();
        let client = &client;
        async move {
            client
                .query_one("SELECT id FROM planets WHERE user_id = $1", &[&user])
                .await
                .unwrap()
                .get::<_, i32>(0)
        }
    };
    let (home, other) = (planet(&ada).await, planet(&bertil).await);
    client
        .batch_execute(
            "UPDATE planets SET small_cargo = 5, metal = 90000, crystal = 80000, deuterium = 70000;
             UPDATE research SET combustion_drive = 2, computer_technology = 3;",
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO construction_queue (planet_id, building_type, level, metal_cost,
                 crystal_cost, deuterium_cost, start_time, end_time)
             VALUES ($1, 'metal_mine', 1, 1, 1, 0, now() - INTERVAL '2 hours',
                     now() - INTERVAL '1 hour')",
            &[&other],
        )
        .await
        .unwrap();
    let target = client
        .query_one(
            "SELECT galaxy, system, position FROM planets WHERE id = $1",
            &[&other],
        )
        .await
        .unwrap();
    let mut flight = launch(&ada, home, "held");
    flight.target_galaxy = target.get(0);
    flight.target_system = target.get(1);
    flight.target_position = target.get(2);
    change(&database, state(UniverseState::Maintenance)).await;
    assert!(database.launch_fleet(flight.clone()).await.is_err());
    let status = "SELECT status FROM construction_queue";
    let held = "SELECT universe_is_held(1)";
    assert!(client.query_one(held, &[]).await.unwrap().get::<_, bool>(0));
    database.process_due_gameplay_queues(50).await.unwrap();
    assert_eq!(
        client
            .query_one(status, &[])
            .await
            .unwrap()
            .get::<_, &str>(0),
        "queued"
    );

    change(&database, state(UniverseState::Online)).await;
    database.process_due_gameplay_queues(50).await.unwrap();
    assert_eq!(
        client
            .query_one(status, &[])
            .await
            .unwrap()
            .get::<_, &str>(0),
        "completed"
    );
    // The same order is accepted now: only the maintenance was in its way.
    database.launch_fleet(flight).await.unwrap();
}

#[tokio::test]
async fn uni_006_due_fleets_wait_for_the_end_of_maintenance() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let ada = database
        .register_account_with_starting_state(account("Ada"))
        .await
        .unwrap()
        .id;
    database
        .register_account_with_starting_state(account("Bertil"))
        .await
        .unwrap();
    client
        .batch_execute(
            "UPDATE planets SET small_cargo = 5, deuterium = 70000;
             UPDATE research SET combustion_drive = 2;",
        )
        .await
        .unwrap();
    let ada_id = ada.parse::<i32>().unwrap();
    let home = client
        .query_one("SELECT id FROM planets WHERE user_id = $1", &[&ada_id])
        .await
        .unwrap()
        .get::<_, i32>(0);
    let target = client
        .query_one(
            "SELECT galaxy, system, position FROM planets WHERE user_id <> $1",
            &[&ada_id],
        )
        .await
        .unwrap();
    let mut flight = launch(&ada, home, "due");
    flight.target_galaxy = target.get(0);
    flight.target_system = target.get(1);
    flight.target_position = target.get(2);
    database.launch_fleet(flight).await.unwrap();
    client
        .execute("UPDATE fleets SET phase_due_at = departed_at", &[])
        .await
        .unwrap();
    change(&database, state(UniverseState::Maintenance)).await;
    // Launch times are whole seconds, up to half a second ahead.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let held = database
        .claim_due_fleet_missions("test", 10, 60)
        .await
        .unwrap();
    assert!(held.is_empty());
    change(&database, state(UniverseState::Online)).await;
    let due = database
        .claim_due_fleet_missions("test", 10, 60)
        .await
        .unwrap();
    assert_eq!(due.len(), 1);
}

#[tokio::test]
async fn weekly_play_hours_preserve_progress_across_closures_and_edits() {
    let site = TestDatabase::create().await;
    let db = site.database();
    let sql = site.client().await;
    let ada = db
        .register_account_with_starting_state(account("Ada"))
        .await
        .unwrap();
    let schedule = serde_json::json!({"timeZone":"UTC","pauseGameplay":true,"windows":[
        {"days":[1,2,3,4,5],"start":"12:00","end":"13:00"},
        {"days":[1,2,3,4,5],"start":"12:30","end":"13:00"},
        {"days":[1,2,3,4,5],"start":"19:00","end":"23:00"}]});
    let row = sql
        .query_one(
            "SELECT
        play_deadline($1,'2026-03-20 22:30Z','2026-03-20 23:30Z')='2026-03-23 12:30Z',
        play_unpaused_deadline($1,'2026-03-23 12:15Z','2026-03-23 19:15Z')='2026-03-23 13:15Z',
        play_deadline($1,'2026-03-23 12:45Z','2026-03-23 13:00Z')='2026-03-23 19:00Z'",
            &[&schedule],
        )
        .await
        .unwrap();
    for i in 0..3 {
        assert!(row.get::<_, bool>(i));
    }
    sql.execute(
        "INSERT INTO construction_queue (planet_id,building_type,level,metal_cost,
        crystal_cost,deuterium_cost,start_time,end_time)
        SELECT id,'metal_mine',1,1,1,0,now(),now()+interval '1 day' FROM planets WHERE user_id=$1",
        &[&ada.id.parse::<i32>().unwrap()],
    )
    .await
    .unwrap();
    change(&db, UniverseChange::PlayHours(schedule)).await;
    assert!(sql
        .query_one(
            "SELECT end_time-start_time>interval '2 days' FROM construction_queue",
            &[]
        )
        .await
        .unwrap()
        .get::<_, bool>(0));
    change(&db, UniverseChange::PlayHours(serde_json::Value::Null)).await;
    assert!(sql
        .query_one(
            "SELECT abs(extract(epoch FROM end_time-start_time)-86400)<10 FROM construction_queue",
            &[]
        )
        .await
        .unwrap()
        .get::<_, bool>(0));
}

#[tokio::test]
async fn weekly_play_hours_follow_civil_time_and_gate_login_without_closing_registration() {
    use platform_db::UniversePlayAccess;
    use serde_json::{json, Value};
    let site = TestDatabase::create().await;
    let database = site.database();
    let sql = site.client().await;
    for (now, day, start, end, expected) in [
        ("2026-03-16 12:00Z", 1, "12:00", "14:00", None),
        (
            "2026-03-16 14:00Z",
            1,
            "12:00",
            "14:00",
            Some("2026-03-23 12:00Z"),
        ),
        ("2026-03-16 00:01Z", 7, "22:00", "01:00", None),
        ("2026-03-16 23:59Z", 1, "22:00", "24:00", None),
        (
            "2026-03-29 00:59Z",
            7,
            "01:30",
            "02:40",
            Some("2026-03-29 01:00Z"),
        ),
        (
            "2026-03-29 00:59Z",
            7,
            "01:30",
            "01:45",
            Some("2026-04-05 00:30Z"),
        ),
        (
            "2026-10-25 00:45Z",
            7,
            "01:00",
            "01:30",
            Some("2026-10-25 01:00Z"),
        ),
        (
            "2026-10-25 00:45Z",
            7,
            "00:00",
            "01:30",
            Some("2026-10-25 01:00Z"),
        ),
        ("2026-10-25 01:10Z", 7, "01:00", "01:30", None),
    ] {
        let schedule =
            json!({"timeZone":"Europe/Lisbon","windows":[{"days":[day],"start":start,"end":end}]});
        let row=sql.query_one("SELECT universe_next_open_at($1,$2::text::timestamptz),extract(epoch FROM $3::text::timestamptz)::bigint", &[&schedule,&now,&expected]).await.unwrap();
        assert_eq!(
            row.get::<_, Option<i64>>(0),
            row.get::<_, Option<i64>>(1),
            "{now} {start}"
        );
    }
    let day: i32 = sql
        .query_one(
            "SELECT extract(isodow FROM (statement_timestamp() AT TIME ZONE 'UTC')::date + 3)::int",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let rules = json!({"timeZone":"UTC","windows":[{"days":[day],"start":"08:00","end":"10:00"},{"days":[day],"start":"06:00","end":"07:00"}]});
    change(&database, UniverseChange::PlayHours(rules.clone())).await;
    let row = database.get_universe(1).await.unwrap().unwrap();
    let next_open_at = row.next_open_at.unwrap();
    assert_eq!(row.play_hours, rules);
    assert_eq!(next_open_at % 86400, 6 * 3600);
    assert!(row.accepts_registrations());
    assert_eq!(
        database.universe_play_access(1).await.unwrap(),
        UniversePlayAccess::OutsideHours { next_open_at }
    );
    let account = database
        .register_account_with_starting_state(account("Clock"))
        .await
        .unwrap();
    assert_eq!(
        database
            .pending_universe_launch(1, &account.id)
            .await
            .unwrap()
            .2,
        Some(next_open_at)
    );
    change(&database, state(UniverseState::Maintenance)).await;
    assert!(matches!(
        database.universe_play_access(1).await.unwrap(),
        UniversePlayAccess::Maintenance { .. }
    ));
    change(&database, state(UniverseState::Online)).await;
    change(&database, UniverseChange::PlayHours(Value::Null)).await;
    assert_eq!(
        database.universe_play_access(1).await.unwrap(),
        UniversePlayAccess::Open
    );
}

#[tokio::test]
async fn invitations_are_atomic_scoped_and_honour_the_launch_clock() {
    use platform_db::{RegistrationDetails, UniversePlayAccess};
    let db = TestDatabase::create().await;
    let database = db.database();
    let sql = db.client().await;
    let now: i64 = sql
        .query_one("SELECT EXTRACT(EPOCH FROM clock_timestamp())::BIGINT", &[])
        .await
        .unwrap()
        .get(0);
    let access = |at, early| UniverseChange::Access {
        launch_at: at,
        preregistration_open: early,
        invitation_only: true,
        show_selector_when_single: false,
    };
    let issue = |byte| UniverseChange::IssueInvitation {
        expires_at: now + 3600,
        max_uses: 1,
        token_hash: vec![byte; 32],
    };
    let details = |byte| RegistrationDetails {
        invitation_hash: Some(vec![byte; 32]),
        ..RegistrationDetails::default()
    };
    let invited = details(7);
    change(&database, access(Some(now + 1800), false)).await;
    change(&database, issue(7)).await;
    assert!(matches!(
        database
            .register_account_with(account("Before"), Some(1), &invited)
            .await,
        Err(AccountCreateError::RegistrationRefused(
            RegistrationUniverseError::Closed { .. }
        ))
    ));
    change(&database, access(Some(now + 1800), true)).await;
    assert!(database.first_open_universe().await.unwrap().is_none());
    assert_eq!(
        database.universe_play_access(1).await.unwrap(),
        UniversePlayAccess::NotOpenYet
    );
    let other:i64=sql.query_one("INSERT INTO universes(name,speed,state,registration_open,invitation_only) VALUES('Other',1,'online',TRUE,TRUE) RETURNING id",&[]).await.unwrap().get(0);
    assert!(matches!(
        database
            .register_account_with(account("Other"), Some(other), &invited)
            .await,
        Err(AccountCreateError::RegistrationRefused(
            RegistrationUniverseError::InvalidInvitation
        ))
    ));
    let (a, b) = tokio::join!(
        database.register_account_with(account("Alice"), Some(1), &invited),
        database.register_account_with(account("Bruno"), Some(1), &invited)
    );
    let (winner, loser) = if let Ok(winner) = a {
        (winner, b)
    } else {
        (b.unwrap(), a)
    };
    assert!(matches!(
        loser,
        Err(AccountCreateError::RegistrationRefused(
            RegistrationUniverseError::InvalidInvitation
        ))
    ));
    assert!(sql.query_one("SELECT last_resource_update=launch_at FROM planets JOIN universes ON universes.id=planets.universe_id WHERE universe_id=1",&[]).await.unwrap().get::<_,bool>(0));
    change(&database, issue(8)).await;
    assert!(matches!(
        database
            .register_account_with(account(&winner.username), Some(1), &details(8))
            .await,
        Err(AccountCreateError::Duplicate)
    ));
    let invitations = database.universe_invitations(1).await.unwrap();
    assert_eq!((invitations[0].uses, invitations[1].uses), (0, 1));
    change(
        &database,
        UniverseChange::RevokeInvitation {
            id: invitations[0].id,
        },
    )
    .await;
    change(&database, access(None, false)).await;
    assert_eq!(
        database.universe_play_access(1).await.unwrap(),
        UniversePlayAccess::Open
    );
    assert!(sql
        .query_one(
            "SELECT last_resource_update<=clock_timestamp() FROM planets WHERE universe_id=1",
            &[]
        )
        .await
        .unwrap()
        .get::<_, bool>(0));
    change(&database, issue(9)).await;
    sql.execute(
        "UPDATE universe_invitations SET expires_at=now()-INTERVAL '1 second' WHERE token_hash=$1",
        &[&vec![9u8; 32]],
    )
    .await
    .unwrap();
    for byte in [7, 8, 9] {
        assert!(matches!(
            database
                .register_account_with(account("Late"), Some(1), &details(byte))
                .await,
            Err(AccountCreateError::RegistrationRefused(
                RegistrationUniverseError::InvalidInvitation
            ))
        ));
    }
    change(&database, issue(10)).await;
    database
        .register_account_with(account("Late"), Some(1), &details(10))
        .await
        .unwrap();
}

#[tokio::test]
async fn season_pass_locks_rules_and_charges_once_only_while_open() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let sql = db.client().await;
    let ladder:i32=sql.query_one("INSERT INTO ladders(code,name,description,universe_id,category,basis,rewards,start_time,end_time)
    VALUES('spring','Spring','Contest',1,'total','score','[]',now()+interval '1 hour',now()+interval '1 day') RETURNING id",&[]).await.unwrap().get(0);
    change(
        &database,
        UniverseChange::Season {
            ladder_id: ladder,
            price: 200,
        },
    )
    .await;
    let world = database
        .list_universes()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.id == 1)
        .unwrap();
    assert!(world.launch_pending && world.preregistration_open);
    assert_eq!(world.season.unwrap()["price"], 200);
    let player = database
        .register_account_in_universe(account("FirstPilot"), Some(1))
        .await
        .unwrap();
    let user = player.id.parse::<i32>().unwrap();
    assert!(database
        .change_universe(
            1,
            UniverseChange::Speed {
                speed: Some(4),
                fleet_speed_multiplier_milli: None
            },
            UniverseActor::HOST
        )
        .await
        .is_err());
    sql.execute("UPDATE users SET email_verified=true WHERE id=$1", &[&user])
        .await
        .unwrap();
    assert!(database.buy_season_pass(user, ladder, 200).await.is_err());
    sql.batch_execute("UPDATE ladders SET start_time=now()-interval '5 minutes'; UPDATE universes SET launch_at=now()-interval '5 minutes' WHERE id=1").await.unwrap();
    assert_eq!(database.season_access(1, user).await.unwrap(), "pass");
    let mut wallet = db.client().await;
    let tx = wallet.transaction().await.unwrap();
    platform_db::post_dark_matter(&tx, 1, user, 1000, "achievement", "prize")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let original = database.player_season(user).await.unwrap()["balance"]
        .as_i64()
        .unwrap();
    assert!(database.buy_season_pass(user, ladder, 1).await.is_err());
    let (a, b) = tokio::join!(
        database.buy_season_pass(user, ladder, 200),
        database.buy_season_pass(user, ladder, 200)
    );
    assert_eq!(a.unwrap() as i64, original - 200);
    assert_eq!(b.unwrap() as i64, original - 200);
    assert_eq!(database.season_access(1, user).await.unwrap(), "open");
    sql.batch_execute("UPDATE ladders SET end_time=now()-interval '1 minute'")
        .await
        .unwrap();
    assert_eq!(database.season_access(1, user).await.unwrap(), "ended");
    assert!(database
        .register_account_in_universe(account("LatePilot"), Some(1))
        .await
        .is_err());
}
