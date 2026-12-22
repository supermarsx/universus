//! An account in the middle of everything is erased, and the game of the others
//! goes on (PRV-010 to PRV-013).

mod fleet_support;
mod privacy_support;

use std::time::{Duration, SystemTime};

use fleet_support::World;
use game_leaderboard::{Board, ScoreCategory};
use platform_db::{
    AllianceFoundInput, CargoShips, CommunicationEvidenceKey, Database, ErasedAccount,
    MarketAcceptInput, MarketListingInput, MessageBox, MessageSendInput, PrivacyError,
    RankingQuery, RepeatedErasure,
};
use platform_testkit::TestDatabase;
use privacy_support::{erase, search, ADMINS};

const NAME: [&str; 2] = ["Raider", "raider@example.test"];

async fn write(world: &World, from: i32, to: &str, body: &str) {
    world
        .database
        .send_player_message(
            from,
            &MessageSendInput {
                command_id: &format!("send-{from}-{to}"),
                recipient: to,
                subject: "Hello",
                body,
            },
        )
        .await
        .unwrap();
}

async fn number(world: &World, sql: &str) -> i64 {
    world.number(sql).await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_game_of_the_others_goes_on_after_an_erasure() {
    let mut world = World::create().await;
    world.move_next_to_attacker(1).await;
    let (gone, stays, friend) = (
        world.attacker.user_id,
        world.defender.user_id,
        world.outsider.user_id,
    );
    let database = &world.database;
    world
        .client
        .batch_execute(
            "INSERT INTO users (id, universe_id, username, email, password_hash)
             VALUES (901, 1, 'AdminOne', 'one@example.test', '!test!'),
                    (902, 1, 'AdminTwo', 'two@example.test', '!test!');
             UPDATE planets SET small_cargo = 200, light_fighter = 200, cruiser = 100",
        )
        .await
        .unwrap();
    for admin in ADMINS {
        world.db.grant_staff_role(admin, "superadmin").await;
    }

    // The founder of an alliance with one member.
    let alliance = database
        .found_alliance(
            gone,
            &AllianceFoundInput {
                name: "Long Voyage".to_string(),
                tag: "LONG".to_string(),
                description: String::new(),
                planet_id: world.attacker.planet_id,
            },
        )
        .await
        .unwrap();
    let application = database
        .apply_to_alliance(friend, alliance, "Please")
        .await
        .unwrap();
    database
        .answer_alliance_application(gone, application, true)
        .await
        .unwrap();

    write(&world, gone, "Settler", "from the one who leaves").await;
    write(&world, stays, "Raider", "to the one who leaves").await;

    // A battle that is over.
    let first = world.mission("battle-one", "attack", "planet", &[("cruiser", 50)]);
    world.launch(first).await.unwrap();
    for _ in 0..2 {
        world.make_due().await;
        world.tick().await;
    }

    // One open offer, and a trade that is under way.
    let ships = CargoShips {
        small_cargo: 20,
        large_cargo: 0,
    };
    let offer = |command: &str, planet_id| MarketListingInput {
        command_id: command.to_string(),
        planet_id,
        offered_resource: "metal".to_string(),
        offered_amount: 30_000,
        wanted_resource: "crystal".to_string(),
        wanted_amount: 20_000,
        ships,
    };
    database
        .create_market_listing(gone, &offer("open", world.attacker.planet_id))
        .await
        .unwrap();
    let trade = database
        .create_market_listing(stays, &offer("trade", world.defender.planet_id))
        .await
        .unwrap();
    database
        .accept_market_listing(
            gone,
            &MarketAcceptInput {
                command_id: "accept".to_string(),
                listing_id: trade.id,
                planet_id: world.attacker.planet_id,
                ships,
            },
        )
        .await
        .unwrap();

    // A fleet under way with a joint group, and one of the other side.
    let second = world.mission("battle-two", "attack", "planet", &[("cruiser", 10)]);
    let lead = world.launch(second).await.unwrap();
    let group = database
        .open_acs_group(&world.attacker.id, world.universe_id, &lead.id)
        .await
        .unwrap();
    database
        .invite_to_acs_group(
            &world.attacker.id,
            world.universe_id,
            &group.to_string(),
            "Bystander",
        )
        .await
        .unwrap();
    let mut visit = world.mission("visit", "transport", "planet", &[("small_cargo", 5)]);
    let home = world.attacker.coordinates;
    visit.user_id = world.defender.id.clone();
    visit.origin_planet_id = world.defender.planet_id.to_string();
    (
        visit.target_galaxy,
        visit.target_system,
        visit.target_position,
    ) = home;
    visit.cargo_metal = 1_000;
    world.launch(visit).await.unwrap();

    // A ban, and a sign-in only through a provider.
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO account_suspensions (user_id, reason, is_active)
             VALUES ({gone}, 'Raider was rude', TRUE);
             UPDATE users SET password_hash = '!external!' WHERE id = {gone};"
        ))
        .await
        .unwrap();
    let holdings = world.holdings(&world.defender).await;

    erase(database, &world.client, gone).await;

    let left = search(&world.client, &NAME).await;
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(world.holdings(&world.defender).await, holdings);

    // The alliance has a new founder.
    let roster = database.alliance_roster(friend, alliance).await.unwrap();
    assert_eq!(roster.len(), 1, "{roster:?}");
    assert_eq!(roster[0].user_id, friend);
    assert_eq!(
        number(
            &world,
            &format!("SELECT founder_id::BIGINT FROM alliances WHERE id = {alliance}")
        )
        .await,
        i64::from(friend)
    );

    // The message is still there, from nobody by name.
    let inbox = database
        .list_player_messages(stays, MessageBox::Inbox, None, None, 50)
        .await
        .unwrap();
    let kept: Vec<_> = inbox.iter().filter(|row| row.subject == "Hello").collect();
    assert_eq!(kept.len(), 1, "{inbox:?}");
    println!("sender of a deleted player: {:?}", kept[0].other);
    let opened = database
        .open_player_message(stays, kept[0].id)
        .await
        .unwrap();
    assert_eq!(opened.body.as_deref(), Some("from the one who leaves"));
    let sent = database
        .list_player_messages(stays, MessageBox::Outbox, None, None, 50)
        .await
        .unwrap();
    assert!(!format!("{sent:?}").contains("Raider"));

    // So is the battle report.
    let reports = database
        .combat_reports_for_user(&world.defender.id, world.universe_id, None, 10)
        .await
        .unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].opponent, None);
    let report = database
        .combat_report_for_user(
            &world.defender.id,
            world.universe_id,
            &reports[0].id.to_string(),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(!format!("{report:?}").contains("Raider"));
    assert_eq!(report.participants.len(), 2);
    assert!(report
        .participants
        .iter()
        .any(|fighter| fighter.side == "attacker" && fighter.username.is_none()));

    let ranking = database
        .ranking_page(&RankingQuery {
            universe_id: world.universe_id,
            board: Board::Players,
            category: ScoreCategory::Total,
            page: Some(1),
            page_size: 50,
            viewer: Some(stays),
        })
        .await
        .unwrap();
    assert!(ranking.entries.iter().all(|entry| entry.id != gone));
    assert!(ranking.entries.iter().any(|entry| entry.id == stays));

    // Everything under way comes to its end.
    for _ in 0..5 {
        world.make_due().await;
        let result = world.tick().await;
        println!("{result:?}");
        database.end_due_market_listings().await.unwrap();
    }
    assert_eq!(
        number(
            &world,
            "SELECT count(*) FROM fleets WHERE status IN ('outbound', 'holding', 'returning')"
        )
        .await,
        0
    );
    assert_eq!(
        number(
            &world,
            "SELECT count(*) FROM market_listings WHERE status IN ('open', 'under_way')"
        )
        .await,
        0
    );
    let states = world
        .client
        .query("SELECT id, status FROM market_listings ORDER BY id", &[])
        .await
        .unwrap();
    for row in states {
        println!("{} {}", row.get::<_, i64>(0), row.get::<_, String>(1));
    }
    let left = search(&world.client, &NAME).await;
    assert!(left.is_empty(), "{left:?}");
    // Their fleets are home, with what they carried or were paid.
    let after = world.holdings(&world.defender).await;
    assert_eq!(after.ships, holdings.ships);
}

fn key() -> CommunicationEvidenceKey {
    CommunicationEvidenceKey::new(vec![7; 32]).unwrap()
}

/// PRV-011: a restored backup knows the account again, in any state.
#[tokio::test(flavor = "multi_thread")]
async fn an_erasure_is_repeated_after_a_restore() {
    // Without the switch to the service role, this one works as the owner.
    let db = TestDatabase::create_empty().await;
    db.migrate().await;
    let client = db.client().await;
    let owner: Database = db.database();
    client
        .batch_execute(
            "INSERT INTO users (id, universe_id, username, email, password_hash, created_at)
             SELECT id, 1, 'Restored' || id, id || '@restored.test', '!test!',
                    now() - INTERVAL '1 year'
             FROM generate_series(601, 606) AS id;
             UPDATE users SET created_at = now() + INTERVAL '1 day' WHERE id = 605;
             INSERT INTO gdpr_requests (id, universe_id, user_id, request_type, status,
                                        idempotency_key, request_source, cooling_off_until)
             VALUES (71, 1, 601, 'erasure', 'cooling_off', 'a', 'player', now() + INTERVAL '3 days'),
                    (72, 1, 602, 'export', 'pending', 'b', 'player', NULL);
             INSERT INTO gdpr_requests (id, universe_id, user_id, request_type, status,
                                        idempotency_key, request_source, cooling_off_until,
                                        cancelled_at, cancelled_by_user_id,
                                        cancellation_reason_code)
             VALUES (73, 1, 603, 'erasure', 'cancelled', 'c', 'player', now(), now(), 603,
                     'changed_mind');
             INSERT INTO privacy_legal_holds (universe_id, user_id, reason, review_on)
             VALUES (1, 604, 'Until the end of a trial', CURRENT_DATE + 10);",
        )
        .await
        .unwrap();
    let erased_at = SystemTime::now() - Duration::from_secs(3_600);
    let account = |user_id, request_id| ErasedAccount {
        universe_id: 1,
        user_id,
        request_id,
        erased_at,
    };

    // The number of the second one's request belongs to another request here.
    let list = [
        account(601, 71),
        account(602, 72),
        account(603, 73),
        account(604, 90),
    ];
    for entry in &list {
        assert_eq!(
            owner.repeat_erasure(entry, &key()).await.unwrap(),
            RepeatedErasure::Erased,
            "{entry:?}"
        );
        assert_eq!(
            owner.repeat_erasure(entry, &key()).await.unwrap(),
            RepeatedErasure::AlreadyErased
        );
    }
    for unknown in [account(605, 95), account(699, 99)] {
        assert_eq!(
            owner.repeat_erasure(&unknown, &key()).await.unwrap(),
            RepeatedErasure::UnknownAccount
        );
    }
    let names: Vec<i32> = client
        .query(
            "SELECT id FROM users WHERE username LIKE 'Restored%' ORDER BY id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(names, [605, 606]);
    let evidence = client
        .query(
            "SELECT user_id, status, erasure_executed_at,
                    retention_until > now() + INTERVAL '5 months'
             FROM gdpr_requests WHERE request_type = 'erasure' ORDER BY user_id",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(evidence.len(), 4);
    for row in &evidence {
        assert_eq!(row.get::<_, String>(1), "completed");
        assert!(
            row.get::<_, bool>(3),
            "{} lost its evidence",
            row.get::<_, i32>(0)
        );
    }
    // The list can be made again from the database, with the first time.
    let again = owner
        .erased_accounts(SystemTime::now() - Duration::from_secs(86_400))
        .await
        .unwrap();
    assert_eq!(again.len(), 4);
    for entry in &again {
        let gap = entry
            .erased_at
            .duration_since(erased_at)
            .unwrap_or_else(|error| error.duration());
        assert!(gap < Duration::from_millis(1), "{gap:?}");
    }

    // A service may not call it: there is no approval in it.
    let served = TestDatabase::create().await;
    assert!(matches!(
        served.database().repeat_erasure(&list[0], &key()).await,
        Err(PrivacyError::Forbidden)
    ));
}
