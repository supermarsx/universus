//! Rules between parts that were built apart: missiles, trades, the treasury,
//! messages, blocks, abandoned colonies and merged universes.
//!
//! Most scenes start with Raider and Settler in one system. Raider has missiles
//! and leads an alliance.

mod fleet_support;

use std::time::Duration;

use fleet_support::{Player, World};
use game_messaging::MessageKind;
use game_universe::{LocalizedText, UniverseState};
use platform_db::{
    AbandonBlocker, AbandonError, AccountCreateInput, AllianceError, AllianceFoundInput,
    CargoShips, GameplayVacationError, MarketAcceptInput, MarketError, MarketListingInput,
    MarketListingRow, MessageBox, MessageReportKind, MessageRow, MessageSendInput, MessagingError,
    MissileAttackRow, MissileLaunchInput, MissileProcessResult, TreasuryMove, TreasuryMoveInput,
    UniverseActor, UniverseChange, UniverseCreateInput, UniverseMergeError,
};

type Place = (i32, i32, i32);

const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};
const SHIPS: CargoShips = CargoShips {
    small_cargo: 0,
    large_cargo: 5,
};

async fn scene() -> World {
    let mut world = World::create().await;
    world.move_next_to_attacker(2).await;
    for player in [&world.attacker, &world.defender, &world.outsider] {
        world
            .stock(
                player.planet_id,
                "large_cargo = 100, missile_silo = 5, interplanetary_missile = 20",
            )
            .await;
        world.research(player, "impulse_drive = 1").await;
    }
    world
}

async fn strike(world: &World, from: (&Player, i32), to: Place, command: &str) -> MissileAttackRow {
    world
        .database
        .launch_missiles(MissileLaunchInput {
            user_id: from.0.id.clone(),
            universe_id: world.universe_id,
            command_id: command.to_string(),
            origin_planet_id: from.1.to_string(),
            target_galaxy: to.0,
            target_system: to.1,
            target_position: to.2,
            missiles: 2,
            primary_target: None,
        })
        .await
        .unwrap()
        .attack
}

async fn missiles_due(world: &World) {
    world
        .client
        .batch_execute(
            "UPDATE missile_attacks
             SET launched_at = launched_at - INTERVAL '1 day',
                 arrives_at = arrives_at - INTERVAL '1 day'
             WHERE status = 'in_flight'",
        )
        .await
        .unwrap();
}

async fn impacts(world: &World) -> MissileProcessResult {
    world
        .database
        .process_due_missile_attacks(100)
        .await
        .unwrap()
}

/// End the current phase of everything in flight.
async fn land(world: &World) {
    world.make_due().await;
    assert_eq!(world.tick().await.errors, Vec::<String>::new());
}

async fn found(world: &World, player: &Player) -> i32 {
    world
        .database
        .found_alliance(
            player.user_id,
            &AllianceFoundInput {
                name: "Raiders".to_string(),
                tag: "RAID".to_string(),
                description: String::new(),
                planet_id: player.planet_id,
            },
        )
        .await
        .unwrap()
}

async fn transfer(
    world: &World,
    player: &Player,
    direction: TreasuryMove,
    command: &str,
    metal: i64,
) -> i32 {
    world
        .database
        .move_alliance_treasury(
            player.user_id,
            direction,
            &TreasuryMoveInput {
                command_id: command.to_string(),
                planet_id: player.planet_id,
                metal,
                crystal: 0,
                deuterium: 0,
                ships: SHIPS,
            },
        )
        .await
        .unwrap()
        .fleet_id
}

/// 30,000 metal for 20,000 crystal.
async fn offer(world: &World, player: &Player, command: &str) -> MarketListingRow {
    world
        .database
        .create_market_listing(
            player.user_id,
            &MarketListingInput {
                command_id: command.to_string(),
                planet_id: player.planet_id,
                offered_resource: "metal".to_string(),
                offered_amount: 30_000,
                wanted_resource: "crystal".to_string(),
                wanted_amount: 20_000,
                ships: SHIPS,
            },
        )
        .await
        .unwrap()
}

fn acceptance(player: &Player, listing_id: i64) -> MarketAcceptInput {
    MarketAcceptInput {
        command_id: format!("buy-{listing_id}"),
        listing_id,
        planet_id: player.planet_id,
        ships: SHIPS,
    }
}

async fn buy(world: &World, player: &Player, listing_id: i64) -> MarketListingRow {
    world
        .database
        .accept_market_listing(player.user_id, &acceptance(player, listing_id))
        .await
        .unwrap()
}

/// All metal, wherever it is: planets, cargo, open listings with their fee, the
/// treasury and what it holds back for withdrawals. And all cargo ships.
async fn everything(world: &World) -> (i64, i64) {
    let metal = world
        .number(
            "SELECT ((SELECT SUM(metal) FROM planets)
                   + (SELECT COALESCE(SUM(cargo_metal), 0) FROM fleets)
                   + (SELECT COALESCE(SUM(fee_amount + CASE WHEN status = 'open'
                                                       THEN offered_amount ELSE 0 END), 0)
                      FROM market_listings WHERE status NOT IN ('cancelled', 'expired'))
                   + (SELECT COALESCE(SUM(metal_treasury), 0) FROM alliances)
                   + (SELECT COALESCE(SUM(metal), 0) FROM alliance_treasury_deliveries
                      WHERE direction = 'withdrawal' AND status = 'under_way'))::BIGINT",
        )
        .await;
    let ships = world
        .number(
            "SELECT ((SELECT SUM(large_cargo) FROM planets)
                   + (SELECT COALESCE(SUM(current_count), 0) FROM fleet_mission_ships)
                   + (SELECT COALESCE(SUM(large_cargo), 0) FROM market_listings
                      WHERE status = 'open'))::BIGINT",
        )
        .await;
    (metal, ships)
}

async fn settle(world: &World, player: &Player, place: Place) -> i32 {
    world
        .client
        .query_one(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position,
                                  rocket_launcher, missile_silo, interplanetary_missile)
             VALUES ($1, $2, 'Colony', $3, $4, $5, 10, 5, 20) RETURNING id",
            &[
                &player.user_id,
                &world.universe_id,
                &place.0,
                &place.1,
                &place.2,
            ],
        )
        .await
        .unwrap()
        .get(0)
}

async fn inbox(world: &World, player: &Player) -> Vec<MessageRow> {
    world
        .database
        .list_player_messages(player.user_id, MessageBox::Inbox, None, None, 100)
        .await
        .unwrap()
}

async fn send(
    world: &World,
    from: i32,
    to: &str,
    key: &str,
) -> Result<platform_db::MessageSendResult, MessagingError> {
    world
        .database
        .send_player_message(
            from,
            &MessageSendInput {
                command_id: key,
                recipient: to,
                subject: "Subject",
                body: "Text",
            },
        )
        .await
}

async fn set_state(world: &World, universe: i64, next: UniverseState) {
    let notice = LocalizedText::new();
    world
        .database
        .change_universe(universe, UniverseChange::State { next, notice }, ADMIN)
        .await
        .unwrap();
}

/// Missions that keep a player from a vacation, in the order they are listed.
async fn vacation_blockers(world: &World, player: &Player) -> Vec<String> {
    match world.database.gameplay_start_vacation(&player.id).await {
        Err(GameplayVacationError::FleetsInFlight(moving)) => {
            moving.into_iter().map(|fleet| fleet.mission).collect()
        }
        other => panic!("{other:?}"),
    }
}

/// PLN-009 with SHP-008. Own missiles in flight block, the missiles of others do
/// not, and find nothing, also when somebody else lives there by then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn own_missiles_block_abandoning_and_incoming_ones_are_lost() {
    for settled_again in [false, true] {
        let world = scene().await;
        let (owner, enemy) = (&world.attacker, &world.defender);
        let place = (owner.coordinates.0, owner.coordinates.1, 9);
        let colony = settle(&world, owner, place).await;
        let colony_id = colony.to_string();
        let own = strike(&world, (owner, colony), enemy.coordinates, "own").await;
        // Missiles from the first planet do not matter.
        strike(&world, (owner, owner.planet_id), enemy.coordinates, "home").await;

        let preview = world
            .database
            .preview_abandon_colony(&owner.id, &colony_id)
            .await
            .unwrap();
        let [AbandonBlocker::FleetsInFlight(moving)] = &preview.blockers[..] else {
            panic!("{preview:?}");
        };
        assert_eq!(moving.len(), 1, "{moving:?}");
        assert_eq!(moving[0].mission, "missile_attack");
        assert_eq!(moving[0].fleet_id, own.id.to_string());
        assert_eq!(moving[0].target, enemy.coordinates);
        assert_eq!(
            world.database.abandon_colony(&owner.id, &colony_id).await,
            Err(AbandonError::Blocked(preview.blockers.clone()))
        );
        missiles_due(&world).await;
        assert_eq!(impacts(&world).await.resolved, 2);

        let incoming = strike(&world, (enemy, enemy.planet_id), place, "incoming").await;
        world
            .database
            .abandon_colony(&owner.id, &colony_id)
            .await
            .expect("missiles of others do not block");
        if settled_again {
            settle(&world, &world.outsider, place).await;
        }
        missiles_due(&world).await;
        let result = impacts(&world).await;
        assert_eq!((result.resolved, result.failed), (1, 0), "{result:?}");

        let reports = world
            .database
            .missile_reports_for_user(&enemy.id, world.universe_id, None, 10)
            .await
            .unwrap();
        let lost = reports
            .iter()
            .find(|report| report.id == incoming.id)
            .unwrap();
        assert_eq!(
            (lost.role.as_str(), lost.outcome.as_str(), lost.target),
            ("attacker", "target_gone", place)
        );
        assert!(lost.destroyed.is_empty());
        assert_eq!(
            world
                .number("SELECT COALESCE(SUM(rocket_launcher), 0)::BIGINT FROM planets")
                .await,
            if settled_again { 10 } else { 0 },
            "the new neighbour is not hit"
        );
        // The one who fired is told, the former owner and the new one are not.
        let told = |messages: Vec<MessageRow>| {
            messages
                .iter()
                .filter_map(|message| message.report.clone())
                .any(|report| report.report_id == incoming.id)
        };
        assert!(told(inbox(&world, enemy).await));
        assert!(!told(inbox(&world, owner).await));
        assert!(inbox(&world, &world.outsider).await.is_empty());
        // What the colony itself fired is still a report with its origin.
        let history = world
            .database
            .missile_report_for_user(&owner.id, world.universe_id, &own.id.to_string())
            .await
            .unwrap()
            .unwrap();
        assert_eq!((history.origin, history.outcome.as_str()), (place, "hit"));
    }
}

/// An impact holds its missiles while it waits for the players. Abandoning must
/// not hold the player while it waits for the missiles.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_impact_and_an_abandonment_do_not_block_each_other() {
    let world = scene().await;
    let (owner, enemy) = (&world.attacker, &world.defender);
    let place = (owner.coordinates.0, owner.coordinates.1, 9);
    let colony = settle(&world, owner, place).await;
    strike(&world, (enemy, enemy.planet_id), place, "held").await;
    let mut impact = world.db.client().await;
    let transaction = impact.transaction().await.unwrap();
    transaction
        .query("SELECT id FROM missile_attacks FOR UPDATE", &[])
        .await
        .unwrap();
    let (database, user, planet) = (world.database.clone(), owner.id.clone(), colony.to_string());
    let abandoned =
        tokio::spawn(async move { database.abandon_colony(&user, &planet).await.map(|_| ()) });
    let waits = "SELECT COUNT(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'";
    for _ in 0..100 {
        if world.number(waits).await > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(world.number(waits).await, 1, "the abandonment waits");
    transaction
        .query(
            "SELECT id FROM users WHERE id = $1 FOR UPDATE NOWAIT",
            &[&owner.user_id],
        )
        .await
        .expect("the player is still free");
    transaction.commit().await.unwrap();
    abandoned.await.unwrap().unwrap();

    // And with the real impact.
    for round in 0..8 {
        let colony = settle(&world, owner, place).await.to_string();
        strike(
            &world,
            (enemy, enemy.planet_id),
            place,
            &format!("r{round}"),
        )
        .await;
        missiles_due(&world).await;
        let (gone, result) = tokio::join!(
            world.database.abandon_colony(&owner.id, &colony),
            impacts(&world)
        );
        gone.unwrap();
        assert_eq!(result.errors, Vec::<String>::new());
        world
            .stock(enemy.planet_id, "interplanetary_missile = 20")
            .await;
        // Skipped while the other held the row: the next run has it.
        impacts(&world).await;
        assert_eq!(
            world
                .number("SELECT COUNT(*) FROM missile_attacks WHERE status = 'in_flight'")
                .await,
            0
        );
    }
}

/// MSG-005: one rule, whichever way a player tries to reach another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_block_means_the_same_for_messages_invitations_and_trades() {
    let world = scene().await;
    let (sender, receiver) = (&world.attacker, &world.defender);
    let database = &world.database;
    found(&world, sender).await;
    let theirs = offer(&world, receiver, "theirs").await.id;
    let ours = offer(&world, sender, "ours").await.id;
    for (case, scope, ends_in, message, other) in [
        ("everything", "all", None, true, true),
        ("ends-later", "all", Some(60), true, true),
        ("is-over", "all", Some(-60), false, false),
        ("messages-only", "messages", None, true, false),
        ("chat-only", "chat", None, false, false),
    ] {
        world
            .client
            .execute(
                "INSERT INTO player_blocks (user_id, blocked_user_id, block_scope, expires_at)
                 VALUES ($1, $2, $3, now() + $4::INTEGER * INTERVAL '1 minute')",
                &[&receiver.user_id, &sender.user_id, &scope, &ends_in],
            )
            .await
            .unwrap();
        let sent = send(&world, sender.user_id, "Settler", case).await;
        if message {
            assert_eq!(sent, Err(MessagingError::Undeliverable), "{case}");
        } else {
            sent.expect(case);
        }
        let invited = database.invite_to_alliance(sender.user_id, "Settler").await;
        match invited {
            Ok(id) => {
                assert!(!other, "{case}: invited");
                database
                    .withdraw_alliance_invitation(sender.user_id, id)
                    .await
                    .unwrap();
            }
            Err(error) => {
                assert!(other, "{case}: {error:?}");
                assert_eq!(error, AllianceError::NotFound("Player"));
            }
        }
        // The blocked player buys, and the one who blocked buys.
        for (buyer, listing) in [(sender, theirs), (receiver, ours)] {
            let quote = database
                .quote_market_acceptance(buyer.user_id, &acceptance(buyer, listing))
                .await;
            assert_eq!(quote.is_err(), other, "{case}: {quote:?}");
            if let Err(error) = quote {
                assert_eq!(
                    error,
                    MarketError::Conflict("Trade with this player is not possible")
                );
            }
        }
        world
            .client
            .batch_execute("DELETE FROM player_blocks")
            .await
            .unwrap();
    }
}

/// FLT-018 for ALL-014: a transport whose arrival keeps failing is tried again,
/// listed for staff, and still holds everything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_treasury_transport_that_fails_is_kept_and_shown_to_staff() {
    let world = scene().await;
    let member = &world.attacker;
    let alliance = found(&world, member).await;
    let start = everything(&world).await;
    transfer(&world, member, TreasuryMove::Deposit, "first", 50_000).await;
    land(&world).await;
    land(&world).await;
    world
        .client
        .batch_execute(
            "CREATE FUNCTION refuse_delivery() RETURNS trigger LANGUAGE plpgsql AS
                 $$ BEGIN RAISE EXCEPTION 'broken on purpose'; END $$;
             CREATE TRIGGER refuse_delivery BEFORE UPDATE OF status ON alliance_treasury_deliveries
                 FOR EACH ROW EXECUTE FUNCTION refuse_delivery();",
        )
        .await
        .unwrap();
    let deposit = transfer(&world, member, TreasuryMove::Deposit, "in", 40_000).await;
    let withdrawal = transfer(&world, member, TreasuryMove::Withdrawal, "out", 30_000).await;
    for attempt in 1..=7 {
        world
            .client
            .batch_execute(
                "UPDATE fleets SET retry_at = NULL, phase_due_at = departed_at
                 WHERE status = 'outbound'",
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        let result = world.tick().await;
        assert_eq!(result.errors.len(), 2, "attempt {attempt}: {result:?}");
        assert_eq!(result.gave_up, if attempt == 5 { 2 } else { 0 });
        let stuck = world.database.stuck_fleets(None).await.unwrap();
        assert_eq!(stuck.len(), if attempt >= 5 { 2 } else { 0 });
        // Between two attempts it is in nobody's way.
        let idle = world.tick().await;
        assert_eq!((idle.arrivals, idle.errors.len()), (0, 0));
        assert_eq!(everything(&world).await, start, "attempt {attempt}");
    }
    let mut stuck = world
        .database
        .stuck_fleets(Some(world.universe_id))
        .await
        .unwrap();
    stuck.sort_by_key(|fleet| fleet.fleet_id);
    for (fleet, (id, cargo, reserve)) in stuck
        .iter()
        .zip([(deposit, 40_000, 0), (withdrawal, 0, 30_000)])
    {
        assert_eq!(
            (fleet.fleet_id, fleet.status.as_str(), fleet.failed_attempts),
            (id, "outbound", 7)
        );
        assert_eq!(fleet.mission_type, "treasury");
        assert_eq!(fleet.treasury_alliance_id, Some(alliance), "{fleet:?}");
        assert_eq!(fleet.cargo_metal, cargo);
        assert_eq!(fleet.treasury_reserve, [reserve, 0, 0]);
        assert_eq!(fleet.ships.get("large_cargo"), Some(&5));
        assert!(fleet.next_attempt_at_unix.is_some());
    }
    assert_eq!(
        world
            .number(
                "SELECT COUNT(*) FROM admin_notifications
                 WHERE notification_type = 'fleet_resolution_failed'"
            )
            .await,
        2,
        "staff hear once of each"
    );
    // It is still a fleet of its owner.
    assert_eq!(
        vacation_blockers(&world, member).await,
        ["treasury", "treasury"]
    );

    world
        .client
        .batch_execute(
            "DROP TRIGGER refuse_delivery ON alliance_treasury_deliveries;
             UPDATE fleets SET retry_at = NULL;",
        )
        .await
        .unwrap();
    land(&world).await;
    assert!(world.database.stuck_fleets(None).await.unwrap().is_empty());
    let view = world
        .database
        .alliance_treasury(member.user_id, None, 10)
        .await
        .unwrap();
    assert_eq!(view.metal, 50_000 + 40_000 - 30_000);
    land(&world).await;
    assert_eq!(everything(&world).await, start);
    assert_eq!(
        world
            .number(&format!(
                "SELECT metal::BIGINT FROM planets WHERE id = {}",
                member.planet_id
            ))
            .await,
        1_000_000 - 60_000
    );
}

/// Trade, treasury and missiles under way at the same time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vacation_maintenance_and_phalanx_with_trade_treasury_and_missiles() {
    let world = scene().await;
    let (raider, settler) = (&world.attacker, &world.defender);
    let (galaxy, system, _) = raider.coordinates;
    world
        .stock(
            world.outsider.planet_id,
            &format!("galaxy = {galaxy}, system = {system}, position = 11"),
        )
        .await;
    let watcher = world.moon_for(&world.outsider, 5_000).await;
    found(&world, raider).await;
    let start = everything(&world).await;
    let listing = offer(&world, raider, "sell").await.id;
    buy(&world, settler, listing).await;
    transfer(&world, raider, TreasuryMove::Deposit, "deposit", 45_678).await;
    strike(
        &world,
        (raider, raider.planet_id),
        settler.coordinates,
        "strike",
    )
    .await;

    // The phalanx knows fleets between planets, and missiles are not a fleet.
    for place in [raider.coordinates, settler.coordinates] {
        world
            .client
            .execute(
                "UPDATE moons SET lunar_base = 1, sensor_phalanx = 3, deuterium = 1000000,
                        last_scan_time = NULL WHERE id = $1",
                &[&watcher],
            )
            .await
            .unwrap();
        let scan = world
            .database
            .phalanx_scan(&world.outsider.id, watcher, place)
            .await
            .unwrap();
        let seen = scan
            .movements
            .iter()
            .map(|movement| movement.mission_type.as_str())
            .collect::<Vec<_>>();
        assert_eq!(seen, ["trade", "trade"]);
    }

    assert_eq!(
        vacation_blockers(&world, raider).await,
        ["trade", "treasury", "missile_attack"]
    );
    assert_eq!(vacation_blockers(&world, settler).await, ["trade"]);

    // Everything is due, and nothing happens before the universe is open again.
    set_state(&world, world.universe_id, UniverseState::Maintenance).await;
    world.make_due().await;
    missiles_due(&world).await;
    let held = world.tick().await;
    assert_eq!((held.arrivals, held.failed), (0, 0));
    assert_eq!(impacts(&world).await, MissileProcessResult::default());
    assert_eq!(everything(&world).await, start);
    let refused = world
        .database
        .move_alliance_treasury(
            raider.user_id,
            TreasuryMove::Deposit,
            &TreasuryMoveInput {
                command_id: "closed".to_string(),
                planet_id: raider.planet_id,
                metal: 1,
                crystal: 0,
                deuterium: 0,
                ships: SHIPS,
            },
        )
        .await;
    assert!(
        matches!(&refused, Err(AllianceError::Invalid(message)) if message.contains("online")),
        "{refused:?}"
    );

    set_state(&world, world.universe_id, UniverseState::Online).await;
    assert_eq!(impacts(&world).await.resolved, 1);
    assert_eq!(world.tick().await.arrivals, 3);
    // On the way home they are still their owners' fleets.
    assert_eq!(
        vacation_blockers(&world, raider).await,
        ["trade", "treasury"]
    );
    land(&world).await;
    assert_eq!(everything(&world).await, start);

    // A buyer whose own fleet is home may leave; the goods still arrive.
    let listing = offer(&world, raider, "slow").await.id;
    let payment = buy(&world, settler, listing)
        .await
        .payment
        .unwrap()
        .fleet_id;
    for _ in 0..2 {
        world
            .client
            .execute(
                "UPDATE fleets SET phase_due_at = departed_at WHERE id = $1",
                &[&payment],
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(world.tick().await.errors, Vec::<String>::new());
    }
    world
        .database
        .gameplay_start_vacation(&settler.id)
        .await
        .expect("no own fleet in flight");
    let metal = format!(
        "SELECT metal::BIGINT FROM planets WHERE id = {}",
        settler.planet_id
    );
    let before = world.number(&metal).await;
    land(&world).await;
    assert_eq!(world.number(&metal).await, before + 30_000);
    land(&world).await;
    assert_eq!(everything(&world).await, start);
    world
        .database
        .gameplay_start_vacation(&raider.id)
        .await
        .expect("all is home");
}

/// A second universe with one player, who lives where Raider lives in the first.
async fn second_universe(world: &World) -> (i64, Player) {
    let id = world
        .database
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
    set_state(world, id, UniverseState::Online).await;
    world
        .database
        .change_universe(
            world.universe_id,
            UniverseChange::Registration(false),
            ADMIN,
        )
        .await
        .unwrap();
    let account = world
        .database
        .register_account_with_starting_state(AccountCreateInput {
            username: "Local".to_string(),
            email: "local@example.test".to_string(),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .unwrap();
    assert_eq!(account.universe_id, Some(id));
    let user_id = account.id.parse::<i32>().unwrap();
    platform_testkit::verify_address(&world.client, user_id).await;
    let coordinates = world.attacker.coordinates;
    let planet_id = world
        .client
        .query_one(
            "UPDATE planets SET galaxy = $2, system = $3, position = $4,
                    metal = 1000000, crystal = 1000000, deuterium = 100000000, large_cargo = 100,
                    metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                    last_resource_update = clock_timestamp()
             WHERE user_id = $1 RETURNING id",
            &[&user_id, &coordinates.0, &coordinates.1, &coordinates.2],
        )
        .await
        .unwrap()
        .get(0);
    let player = Player {
        id: account.id,
        user_id,
        planet_id,
        coordinates,
    };
    (id, player)
}

/// UNI-009 and UNI-010 with everything batch 3 added.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_waits_for_traffic_and_keeps_messages_listings_and_treasury() {
    let world = scene().await;
    let (raider, settler) = (&world.attacker, &world.defender);
    let source = world.universe_id;
    let (target, local) = second_universe(&world).await;
    let database = &world.database;
    let unknown = send(&world, raider.user_id, "Local", "too-early").await;
    assert_eq!(unknown, Err(MessagingError::Undeliverable));
    let written = send(&world, raider.user_id, "Settler", "before")
        .await
        .unwrap()
        .message_id;
    found(&world, raider).await;
    transfer(&world, raider, TreasuryMove::Deposit, "stock", 50_000).await;
    land(&world).await;
    land(&world).await;
    let sold = offer(&world, raider, "sold").await.id;
    let cancelled = offer(&world, raider, "cancelled").await.id;

    // Missiles, a treasury transport and a trade are under way.
    let attack = strike(
        &world,
        (raider, raider.planet_id),
        settler.coordinates,
        "strike",
    )
    .await;
    transfer(&world, raider, TreasuryMove::Withdrawal, "out", 10_000).await;
    let running = offer(&world, settler, "running").await.id;
    buy(&world, raider, running).await;
    let start = everything(&world).await;
    for universe in [source, target] {
        set_state(&world, universe, UniverseState::Maintenance).await;
    }
    for (from, into) in [(source, target), (target, source)] {
        let plan = database.plan_universe_merge(from, into).await.unwrap();
        let codes = plan
            .blockers
            .iter()
            .map(|blocker| (blocker.code, blocker.count))
            .collect::<Vec<_>>();
        assert_eq!(codes, [("fleets_in_flight", 3), ("missiles_in_flight", 1)]);
        assert!(matches!(
            database
                .merge_universes(from, into, &plan.digest, ADMIN)
                .await,
            Err(UniverseMergeError::Blocked(_))
        ));
    }
    assert_eq!(everything(&world).await, start);

    set_state(&world, source, UniverseState::Online).await;
    missiles_due(&world).await;
    assert_eq!(impacts(&world).await.resolved, 1);
    land(&world).await;
    land(&world).await;
    set_state(&world, source, UniverseState::Maintenance).await;
    let plan = database.plan_universe_merge(source, target).await.unwrap();
    assert_eq!(plan.blockers, []);
    assert_eq!(plan.relocations.len(), 1, "Raider and Local collide");
    assert_eq!(plan.relocations[0].planet_id, raider.planet_id);
    let letters = [inbox(&world, raider).await, inbox(&world, settler).await];
    database
        .merge_universes(source, target, &plan.digest, ADMIN)
        .await
        .expect("merge");
    assert_eq!(everything(&world).await, start);
    set_state(&world, target, UniverseState::Online).await;

    // Messages and reports are the same, and can be opened.
    assert_eq!(
        [inbox(&world, raider).await, inbox(&world, settler).await],
        letters
    );
    let opened = database
        .open_player_message(settler.user_id, written)
        .await
        .unwrap();
    assert_eq!(opened.body.as_deref(), Some("Text"));
    for player in [raider, settler] {
        let report = inbox(&world, player)
            .await
            .into_iter()
            .find_map(|message| message.report)
            .expect("the missile report");
        assert_eq!(
            (report.kind, report.report_id),
            (MessageReportKind::Missiles, attack.id)
        );
        assert!(database
            .missile_report_for_user(&player.id, target, &attack.id.to_string())
            .await
            .unwrap()
            .is_some());
    }
    // The two universes can write to each other.
    send(&world, raider.user_id, "Local", "after")
        .await
        .unwrap();
    assert_eq!(inbox(&world, &local).await[0].kind, MessageKind::Player);

    // One listing returns what it held, the other is sold to a player of the
    // other universe, from the planet's new place.
    database
        .cancel_market_listing(raider.user_id, cancelled)
        .await
        .unwrap();
    assert_eq!(everything(&world).await, start);
    let trade = buy(&world, &local, sold).await;
    assert_eq!(trade.status, "under_way");
    // The treasury is where it was, with the same stock.
    let view = database
        .alliance_treasury(raider.user_id, None, 10)
        .await
        .unwrap();
    assert_eq!(view.metal, 40_000);
    assert_eq!(view.place, (raider.coordinates.0, raider.coordinates.1, 16));
    transfer(&world, raider, TreasuryMove::Deposit, "later", 5_000).await;
    land(&world).await;
    land(&world).await;
    assert_eq!(
        database
            .market_listing(local.user_id, sold)
            .await
            .unwrap()
            .status,
        "completed"
    );
    assert_eq!(
        database
            .alliance_treasury(raider.user_id, None, 10)
            .await
            .unwrap()
            .metal,
        45_000
    );
    assert_eq!(everything(&world).await, start);
}

/// Step 225 on a database that has missile reports already.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn earlier_missile_reports_get_into_the_inbox_as_read() {
    let world = scene().await;
    let (raider, settler) = (&world.attacker, &world.defender);
    let place = (raider.coordinates.0, raider.coordinates.1, 9);
    let colony = settle(&world, settler, place).await;
    let hit = strike(
        &world,
        (raider, raider.planet_id),
        settler.coordinates,
        "hit",
    )
    .await;
    let lost = strike(&world, (raider, raider.planet_id), place, "lost").await;
    world
        .database
        .abandon_colony(&settler.id, &colony.to_string())
        .await
        .unwrap();
    missiles_due(&world).await;
    assert_eq!(impacts(&world).await.resolved, 2);
    world
        .client
        .batch_execute("DELETE FROM messages")
        .await
        .unwrap();
    for _ in 0..2 {
        world
            .client
            .batch_execute(include_str!(
                "../../../database/sql/steps/225_missile_reports_in_inbox.sql"
            ))
            .await
            .unwrap();
        for (player, expected) in [(raider, vec![lost.id, hit.id]), (settler, vec![hit.id])] {
            let messages = inbox(&world, player).await;
            assert!(messages.iter().all(|message| !message.unread));
            let mut ids = messages
                .iter()
                .map(|message| message.report.as_ref().unwrap().report_id)
                .collect::<Vec<_>>();
            ids.sort_unstable_by(|one, other| other.cmp(one));
            assert_eq!(ids, expected);
        }
    }
}
