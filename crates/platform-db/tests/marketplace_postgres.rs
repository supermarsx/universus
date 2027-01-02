//! The marketplace settled by delivery, on the migrated schema (MKT-001 to
//! MKT-013). `world.attacker` sells and `world.defender` buys.

mod fleet_support;

use std::time::Duration;

use fleet_support::{Player, World};
use game_universe::{LocalizedText, UniverseState};
use platform_db::{
    planet_has_open_trade, AccountCreateInput, CargoShips, CommunicationEvidenceKey, Database,
    FleetWriteError, GameplayVacationError, MarketAcceptInput, MarketError, MarketFilter,
    MarketListingInput, MarketListingRow, MarketSort, PrivacyAdminDecision,
    PrivacyAdminDecisionInput, PrivacyRequestCreateInput, PrivacyRequestType, UniverseActor,
    UniverseChange, UniverseCreateInput,
};

const SHIPS: CargoShips = CargoShips {
    small_cargo: 0,
    large_cargo: 5,
};
const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};

/// All that exists or has been used up on purpose: on planets, in fleets, held
/// by open listings and by treasuries, burnt as fuel, and paid as fee. No step
/// of a trade changes it.
async fn everything(world: &World) -> [i64; 4] {
    let row = world
        .client
        .query_one(
            "WITH held AS (
                 SELECT metal::NUMERIC, crystal::NUMERIC, deuterium::NUMERIC,
                        small_cargo::NUMERIC + large_cargo AS ships FROM planets
                 UNION ALL
                 SELECT cargo_metal, cargo_crystal, cargo_deuterium + fuel_consumed,
                        (SELECT COALESCE(SUM(current_count), 0)
                         FROM fleet_mission_ships WHERE fleet_id = fleets.id)
                 FROM fleets
                 UNION ALL
                 SELECT CASE WHEN offered_resource = 'metal' THEN amount ELSE 0 END,
                        CASE WHEN offered_resource = 'crystal' THEN amount ELSE 0 END,
                        CASE WHEN offered_resource = 'deuterium' THEN amount ELSE 0 END + fuel,
                        ships
                 FROM (SELECT offered_resource,
                              fee_amount + CASE WHEN status = 'open' THEN offered_amount ELSE 0 END
                                  AS amount,
                              CASE WHEN status = 'open' THEN fuel_reserved ELSE 0 END AS fuel,
                              CASE WHEN status = 'open' THEN small_cargo + large_cargo ELSE 0 END
                                  AS ships
                       FROM market_listings WHERE status NOT IN ('cancelled', 'expired')) AS listing
             )
             SELECT SUM(metal)::BIGINT, SUM(crystal)::BIGINT, SUM(deuterium)::BIGINT,
                    SUM(ships)::BIGINT FROM held",
            &[],
        )
        .await
        .unwrap();
    [row.get(0), row.get(1), row.get(2), row.get(3)]
}

async fn market() -> World {
    let mut world = World::create().await;
    world.move_next_to_attacker(3).await;
    for planet in [
        world.attacker.planet_id,
        world.defender.planet_id,
        world.outsider.planet_id,
    ] {
        world
            .stock(planet, "small_cargo = 10, large_cargo = 100")
            .await;
    }
    world
}

/// 30,000 metal for 20,000 crystal: exactly the reference ratio.
fn offer(world: &World, command: &str) -> MarketListingInput {
    MarketListingInput {
        command_id: command.to_string(),
        planet_id: world.attacker.planet_id,
        offered_resource: "metal".to_string(),
        offered_amount: 30_000,
        wanted_resource: "crystal".to_string(),
        wanted_amount: 20_000,
        ships: SHIPS,
    }
}

#[tokio::test]
async fn tied_market_prices_have_stable_pages_and_empty_pages_keep_the_count() {
    let world = market().await;
    let first = list(&world, "first").await;
    let last = list(&world, "last").await;
    for (page, expected) in [(1, Some(last.id)), (2, Some(first.id)), (3, None)] {
        let filter = MarketFilter {
            page,
            page_size: 1,
            sort: MarketSort::Price,
            min_price: Some(1000),
            max_price: Some(1000),
            ..MarketFilter::default()
        };
        let (rows, total) = world
            .database
            .market_listings(world.defender.user_id, &filter)
            .await
            .unwrap();
        assert_eq!(total, 2);
        assert_eq!(rows.len(), usize::from(expected.is_some()));
        assert_eq!(rows.first().map(|listing| listing.id), expected);
    }
}

async fn list(world: &World, command: &str) -> MarketListingRow {
    world
        .database
        .create_market_listing(world.attacker.user_id, &offer(world, command))
        .await
        .expect("listing")
}

fn acceptance(player: &Player, listing_id: i64, command: &str) -> MarketAcceptInput {
    MarketAcceptInput {
        command_id: command.to_string(),
        listing_id,
        planet_id: player.planet_id,
        ships: SHIPS,
    }
}

async fn accept(world: &World, listing_id: i64) -> MarketListingRow {
    world
        .database
        .accept_market_listing(
            world.defender.user_id,
            &acceptance(&world.defender, listing_id, "buy"),
        )
        .await
        .expect("trade")
}

async fn seen(world: &World, listing_id: i64) -> MarketListingRow {
    world
        .database
        .market_listing(world.attacker.user_id, listing_id)
        .await
        .unwrap()
}

async fn planet(world: &World, planet_id: i32) -> [i64; 4] {
    let row = world
        .client
        .query_one(
            "SELECT metal::BIGINT, crystal::BIGINT, deuterium::BIGINT, large_cargo::BIGINT
             FROM planets WHERE id = $1",
            &[&planet_id],
        )
        .await
        .unwrap();
    [row.get(0), row.get(1), row.get(2), row.get(3)]
}

/// End the current phase of one fleet only.
async fn land(world: &World, fleet_id: i32) {
    world
        .client
        .execute(
            "UPDATE fleets SET phase_due_at = departed_at WHERE id = $1",
            &[&fleet_id],
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let result = world.tick().await;
    assert_eq!(result.errors, Vec::<String>::new());
}

async fn land_all(world: &World) {
    world.make_due().await;
    let result = world.tick().await;
    assert_eq!(result.errors, Vec::<String>::new());
}

async fn expire(world: &World, listing_id: i64) {
    world
        .client
        .execute(
            "UPDATE market_listings
             SET created_at = created_at - INTERVAL '49 hours',
                 expires_at = expires_at - INTERVAL '49 hours'
             WHERE id = $1",
            &[&listing_id],
        )
        .await
        .unwrap();
}

fn conflict<T: std::fmt::Debug>(result: Result<T, MarketError>) {
    assert!(
        matches!(result, Err(MarketError::Conflict(_))),
        "{result:?}"
    );
}

/// A second, empty planet for a player, far from the others.
async fn colony(world: &World, player: &Player) -> i32 {
    world
        .client
        .query_one(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position,
                                  metal, crystal, deuterium)
             VALUES ($1, $2, 'Colony', 7, 300 + $1, 9, 0, 0, 0) RETURNING id",
            &[&player.user_id, &world.universe_id],
        )
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
async fn bot_repricing_preserves_escrow_and_invalidates_the_old_quote() {
    let world = market().await;
    let db = &world.database;
    let seller = world.attacker.user_id;
    let buyer = world.defender.user_id;
    let original = list(&world, "post").await;
    let reprice = |user, amount| db.reprice_bot_market_listing(user, original.id, amount, "edit");
    assert!(matches!(
        reprice(seller, 21_000).await,
        Err(MarketError::Forbidden(_))
    ));
    world
        .client
        .execute(
            "UPDATE users SET is_bot = TRUE, show_bot_badge = FALSE WHERE id = $1",
            &[&seller],
        )
        .await
        .unwrap();
    world.client.execute(
        "INSERT INTO bots (user_id, personality, difficulty, seed, active_from_hour, active_hours, actions_per_hour)
         VALUES ($1, 'trader', 5, 1, 0, 24, 2)",
        &[&seller],
    ).await.unwrap();
    assert!(matches!(
        reprice(buyer, 21_000).await,
        Err(MarketError::Forbidden(_))
    ));
    assert!(matches!(
        reprice(seller, 21_000).await,
        Err(MarketError::RateLimited { .. })
    ));
    world.client.execute(
        "UPDATE market_listings SET created_at = created_at - INTERVAL '31 minutes' WHERE id = $1",
        &[&original.id],
    ).await.unwrap();
    let before = seen(&world, original.id).await;
    let held = everything(&world).await;
    let stale = acceptance(&world.defender, original.id, "buy");
    db.quote_market_acceptance(buyer, &stale).await.unwrap();
    assert!(matches!(
        reprice(seller, 1).await,
        Err(MarketError::Invalid(_))
    ));
    conflict(reprice(seller, 20_000).await);
    let edited = reprice(seller, 21_000).await.unwrap();
    assert_ne!(before.id, edited.id);
    assert!(edited.repriced_at_unix.is_some());
    assert_eq!(
        edited,
        MarketListingRow {
            id: edited.id,
            wanted_amount: 21_000,
            price_milli: 1050,
            repriced_at_unix: edited.repriced_at_unix,
            ..before
        }
    );
    assert_eq!(list(&world, "post").await, edited);
    assert!(matches!(
        db.reprice_bot_market_listing(seller, edited.id, 22_000, "again")
            .await,
        Err(MarketError::RateLimited { .. })
    ));
    assert!(matches!(
        db.accept_market_listing(buyer, &stale).await,
        Err(MarketError::NotFound(_))
    ));
    assert_eq!(everything(&world).await, held);
    assert_eq!(accept(&world, edited.id).await.wanted_amount, 21_000);
    assert!(matches!(
        db.reprice_bot_market_listing(seller, edited.id, 22_000, "closed")
            .await,
        Err(MarketError::Gone)
    ));
    assert_eq!(everything(&world).await, held);
}

#[tokio::test]
async fn scoped_marketplace_fee_applies_to_quotes_and_new_orders() {
    let world = market().await;
    world.client.execute("UPDATE universes SET game_settings=game_settings||jsonb_build_object('marketplace.fee_percent','5') WHERE id=$1", &[&world.universe_id]).await.unwrap();
    let quote = world
        .database
        .quote_market_listing(world.attacker.user_id, &offer(&world, ""))
        .await
        .unwrap();
    assert_eq!(quote.fee_amount, 1_500);
    assert_eq!(list(&world, "one").await.fee_amount, quote.fee_amount);
}

#[tokio::test]
async fn mkt_004_goods_arrive_only_with_the_fleets() {
    let world = market().await;
    let start = everything(&world).await;
    let (seller, buyer) = (world.attacker.planet_id, world.defender.planet_id);
    let seller_before = planet(&world, seller).await;
    let buyer_before = planet(&world, buyer).await;

    let quote = world
        .database
        .quote_market_listing(world.attacker.user_id, &offer(&world, ""))
        .await
        .unwrap();
    assert_eq!(planet(&world, seller).await, seller_before, "only a quote");
    let listing = list(&world, "one").await;
    assert_eq!(
        (quote.fee_amount, quote.fuel_reserved),
        (listing.fee_amount, listing.fuel_reserved)
    );
    assert_eq!(listing.fee_amount, 3_000, "10%");
    assert_eq!(listing.price_milli, 1_000);
    assert_eq!(
        listing.expires_at_unix - listing.created_at_unix,
        48 * 3_600
    );
    let reserved = planet(&world, seller).await;
    assert_eq!(reserved[0], seller_before[0] - 33_000);
    assert_eq!(reserved[2], seller_before[2] - listing.fuel_reserved);
    assert_eq!(reserved[3], 95);
    assert_eq!(everything(&world).await, start);
    // The same request again lists nothing more.
    assert_eq!(list(&world, "one").await, listing);

    let quote = world
        .database
        .quote_market_acceptance(
            world.defender.user_id,
            &acceptance(&world.defender, listing.id, ""),
        )
        .await
        .unwrap();
    assert_eq!(seen(&world, listing.id).await.status, "open");
    let trade = accept(&world, listing.id).await;
    let (goods, payment) = (trade.goods.clone().unwrap(), trade.payment.clone().unwrap());
    assert_eq!(quote.payment.unwrap().fuel_consumed, payment.fuel_consumed);
    assert_eq!(accept(&world, listing.id).await, trade, "the same request");
    assert!(goods.fuel_consumed < listing.fuel_reserved);
    assert_eq!(
        planet(&world, seller).await[2],
        seller_before[2] - goods.fuel_consumed,
        "the fuel that is not needed is back"
    );
    let paid = planet(&world, buyer).await;
    assert_eq!(paid[0], buyer_before[0], "nothing before the fleet lands");
    assert_eq!(paid[1], buyer_before[1] - 20_000);
    assert_eq!(world.tick().await.arrivals, 0, "nothing is due yet");
    assert_eq!(everything(&world).await, start);

    // The first delivery can be used before the second lands (MKT-006).
    land(&world, goods.fleet_id).await;
    assert_eq!(planet(&world, buyer).await[0], buyer_before[0] + 30_000);
    assert_eq!(planet(&world, seller).await[1], seller_before[1]);
    let half = seen(&world, listing.id).await;
    assert_eq!(half.status, "under_way");
    assert_eq!(half.goods.unwrap().delivered, Some(true));
    assert_eq!(half.payment.unwrap().delivered, None);
    assert_eq!(everything(&world).await, start);

    land(&world, payment.fleet_id).await;
    let done = seen(&world, listing.id).await;
    assert_eq!(done.status, "completed");
    assert!(done.ended_at_unix.is_some());
    assert_eq!(planet(&world, seller).await[1], seller_before[1] + 20_000);
    land_all(&world).await;
    assert_eq!(planet(&world, seller).await[3], 100, "the ships are home");
    assert_eq!(planet(&world, buyer).await[3], 100);
    assert_eq!(everything(&world).await, start);
    for player in [&world.attacker, &world.defender] {
        let kinds = world.notices(player).await;
        assert!(kinds.iter().any(|(kind, _)| kind == "trade_complete"));
        let history = world
            .database
            .market_history(player.user_id, None, 10)
            .await
            .unwrap();
        assert_eq!(history.len(), 1);
    }
    assert!(world
        .database
        .market_history(world.outsider.user_id, None, 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        world
            .database
            .market_listing(world.outsider.user_id, listing.id)
            .await,
        Err(MarketError::NotFound("Listing"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn mkt_004_fifty_acceptances_at_once_make_one_trade() {
    let world = market().await;
    let start = everything(&world).await;
    let listing = list(&world, "one").await;
    let mut tasks = Vec::new();
    for index in 0..50 {
        let buyer = if index % 2 == 0 {
            &world.defender
        } else {
            &world.outsider
        };
        let input = acceptance(buyer, listing.id, &format!("buy-{index}"));
        let (database, user_id) = (world.database.clone(), buyer.user_id);
        tasks.push(tokio::spawn(async move {
            database.accept_market_listing(user_id, &input).await
        }));
    }
    let mut trades = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => trades += 1,
            Err(MarketError::Gone) => {}
            Err(error) => panic!("{error:?}"),
        }
    }
    assert_eq!(trades, 1);
    assert_eq!(world.number("SELECT COUNT(*) FROM fleets").await, 2);
    assert_eq!(everything(&world).await, start);
    land_all(&world).await;
    land_all(&world).await;
    assert_eq!(seen(&world, listing.id).await.status, "completed");
    assert_eq!(everything(&world).await, start);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mkt_008_cancel_and_expiry_return_everything_once() {
    let world = market().await;
    let (seller, seller_id) = (world.attacker.planet_id, world.attacker.user_id);
    let before = planet(&world, seller).await;
    let start = everything(&world).await;

    let cancelled = list(&world, "cancel").await;
    assert_eq!(
        world
            .database
            .cancel_market_listing(world.defender.user_id, cancelled.id)
            .await,
        Err(MarketError::Forbidden("This is not your listing"))
    );
    let (a, b) = tokio::join!(
        world
            .database
            .cancel_market_listing(seller_id, cancelled.id),
        world
            .database
            .cancel_market_listing(seller_id, cancelled.id)
    );
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(planet(&world, seller).await, before);

    let expired = list(&world, "expire").await;
    let sweep = world.database.end_due_market_listings().await.unwrap();
    assert_eq!((sweep.expired, sweep.cancelled), (0, 0));
    expire(&world, expired.id).await;
    let late = acceptance(&world.defender, expired.id, "late");
    assert_eq!(
        world
            .database
            .accept_market_listing(world.defender.user_id, &late)
            .await,
        Err(MarketError::Gone),
        "expired, even before the clean-up"
    );
    let mut sweeps = Vec::new();
    for _ in 0..4 {
        let database = world.database.clone();
        sweeps.push(tokio::spawn(async move {
            database.end_due_market_listings().await.unwrap()
        }));
    }
    let mut ended = 0;
    for sweep in sweeps {
        let sweep = sweep.await.unwrap();
        assert!(sweep.errors.is_empty(), "{:?}", sweep.errors);
        ended += sweep.expired;
    }
    assert_eq!(ended, 1);
    assert_eq!(planet(&world, seller).await, before);
    assert_eq!(seen(&world, expired.id).await.status, "expired");

    // Cancel and accept at the same moment: one of them wins.
    for round in 0..6 {
        let listing = list(&world, &format!("race-{round}")).await;
        let input = acceptance(&world.defender, listing.id, &format!("race-{round}"));
        let (cancel, trade) = tokio::join!(
            world.database.cancel_market_listing(seller_id, listing.id),
            world
                .database
                .accept_market_listing(world.defender.user_id, &input)
        );
        assert_ne!(cancel.is_ok(), trade.is_ok(), "{cancel:?} {trade:?}");
        assert_eq!(everything(&world).await, start);
    }
    // A trade that runs cannot be cancelled.
    let running = list(&world, "running").await;
    accept(&world, running.id).await;
    assert_eq!(
        world
            .database
            .cancel_market_listing(seller_id, running.id)
            .await,
        Err(MarketError::Gone)
    );
}

#[tokio::test]
async fn mkt_003_you_cannot_list_or_pay_with_what_you_lack() {
    let world = market().await;
    let start = everything(&world).await;
    let (database, seller) = (&world.database, world.attacker.user_id);
    let try_list = |input: MarketListingInput| async move {
        database.create_market_listing(seller, &input).await
    };
    // The goods are there, the goods and the fee are not.
    world.stock(world.attacker.planet_id, "metal = 32999").await;
    let short = everything(&world).await;
    assert_eq!(
        try_list(offer(&world, "a")).await,
        Err(MarketError::InsufficientResources)
    );
    world
        .stock(world.attacker.planet_id, "metal = 1000000, deuterium = 1")
        .await;
    assert_eq!(
        try_list(offer(&world, "b")).await,
        Err(MarketError::InsufficientResources),
        "no fuel"
    );
    world
        .stock(
            world.attacker.planet_id,
            "deuterium = 100000000, large_cargo = 4",
        )
        .await;
    assert_eq!(
        try_list(offer(&world, "c")).await,
        Err(MarketError::InsufficientShips)
    );
    world
        .stock(world.attacker.planet_id, "large_cargo = 100")
        .await;
    assert_ne!(short, start);
    for (input, why) in [
        (
            MarketListingInput {
                ships: CargoShips {
                    small_cargo: 1,
                    large_cargo: 0,
                },
                ..offer(&world, "d")
            },
            "too little room",
        ),
        (
            MarketListingInput {
                ships: CargoShips::default(),
                ..offer(&world, "e")
            },
            "no ships",
        ),
        (
            MarketListingInput {
                ships: CargoShips {
                    small_cargo: -1,
                    large_cargo: 10,
                },
                ..offer(&world, "f")
            },
            "negative ships",
        ),
        (
            MarketListingInput {
                offered_amount: -30_000,
                ..offer(&world, "g")
            },
            "negative amount",
        ),
        (
            MarketListingInput {
                offered_resource: "dark_matter".to_string(),
                ..offer(&world, "h")
            },
            "not a resource",
        ),
        (
            MarketListingInput {
                wanted_amount: 40_001,
                ..offer(&world, "i")
            },
            "more than twice the reference",
        ),
        (
            MarketListingInput {
                wanted_amount: 9_999,
                ..offer(&world, "j")
            },
            "less than half of the reference",
        ),
    ] {
        let result = try_list(input).await;
        assert!(
            matches!(result, Err(MarketError::Invalid(_))),
            "{why}: {result:?}"
        );
    }
    let foreign = MarketListingInput {
        planet_id: world.defender.planet_id,
        ..offer(&world, "k")
    };
    assert_eq!(
        try_list(foreign).await,
        Err(MarketError::NotFound("Planet"))
    );
    assert_eq!(everything(&world).await, start, "refusals change nothing");

    let listing = list(&world, "good").await;
    let buy = |command: &'static str| {
        let input = acceptance(&world.defender, listing.id, command);
        async move {
            database
                .accept_market_listing(world.defender.user_id, &input)
                .await
        }
    };
    let own = acceptance(&world.attacker, listing.id, "own");
    conflict(database.accept_market_listing(seller, &own).await);
    world
        .stock(world.defender.planet_id, "crystal = 19999")
        .await;
    assert_eq!(buy("a").await, Err(MarketError::InsufficientResources));
    world
        .stock(
            world.defender.planet_id,
            "crystal = 1000000, large_cargo = 4",
        )
        .await;
    assert_eq!(buy("b").await, Err(MarketError::InsufficientShips));
    world
        .stock(world.defender.planet_id, "large_cargo = 100")
        .await;
    world
        .research(&world.defender, "computer_technology = 0")
        .await;
    let transport = platform_db::FleetLaunchInput {
        user_id: world.defender.id.clone(),
        origin_planet_id: world.defender.planet_id.to_string(),
        target_position: world.attacker.coordinates.2,
        ..world.mission("slot", "transport", "planet", &[("small_cargo", 1)])
    };
    world.launch(transport).await.unwrap();
    assert_eq!(buy("c").await, Err(MarketError::FleetSlotsExhausted));
    world
        .research(&world.defender, "computer_technology = 5")
        .await;
    assert_eq!(seen(&world, listing.id).await.status, "open");
    buy("d").await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mkt_013_limits_blocks_vacation_and_warnings() {
    let world = market().await;
    let (database, seller) = (&world.database, world.attacker.user_id);
    world.setting("marketplace.max_open_listings", "2").await;
    let mut tasks = Vec::new();
    for index in 0..6 {
        let (database, input) = (database.clone(), offer(&world, &format!("many-{index}")));
        tasks.push(tokio::spawn(async move {
            database.create_market_listing(seller, &input).await
        }));
    }
    let mut created = Vec::new();
    for task in tasks {
        match task.await.unwrap() {
            Ok(listing) => created.push(listing.id),
            result => conflict(result),
        }
    }
    assert_eq!(created.len(), 2, "also for simultaneous requests");
    world.setting("marketplace.listings_per_hour", "2").await;
    for id in &created {
        database.cancel_market_listing(seller, *id).await.unwrap();
    }
    // Cancelling does not make room for more within the hour (SEC-009).
    match database
        .create_market_listing(seller, &offer(&world, "third"))
        .await
    {
        Err(MarketError::RateLimited {
            retry_after_seconds,
        }) => assert!((3_500..=3_600).contains(&retry_after_seconds)),
        other => panic!("{other:?}"),
    }
    world.setting("marketplace.listings_per_hour", "100").await;

    // A block in either direction.
    let listing = list(&world, "blocked").await;
    let buy = acceptance(&world.defender, listing.id, "buy");
    let buyer = world.defender.user_id;
    for (one, other) in [(seller, buyer), (buyer, seller)] {
        world
            .client
            .execute(
                "INSERT INTO player_blocks (user_id, blocked_user_id, block_scope)
                 VALUES ($1, $2, 'all')",
                &[&one, &other],
            )
            .await
            .unwrap();
        conflict(database.accept_market_listing(buyer, &buy).await);
        world
            .client
            .execute("DELETE FROM player_blocks", &[])
            .await
            .unwrap();
    }

    // Vacation of the seller hides the listing, of the buyer forbids the trade.
    let vacation = |user_id: i32, on: bool| {
        let client = &world.client;
        async move {
            client
                .execute(
                    "UPDATE users SET vacation_mode = $2,
                         vacation_started_at = CASE WHEN $2 THEN now() END WHERE id = $1",
                    &[&user_id, &on],
                )
                .await
                .unwrap();
        }
    };
    let filter = MarketFilter {
        page: 1,
        page_size: 10,
        ..MarketFilter::default()
    };
    assert_eq!(database.market_listings(buyer, &filter).await.unwrap().1, 1);
    vacation(seller, true).await;
    assert_eq!(database.market_listings(buyer, &filter).await.unwrap().1, 0);
    conflict(database.accept_market_listing(buyer, &buy).await);
    conflict(
        database
            .create_market_listing(seller, &offer(&world, "away"))
            .await,
    );
    vacation(seller, false).await;
    vacation(buyer, true).await;
    conflict(database.accept_market_listing(buyer, &buy).await);
    vacation(buyer, false).await;
    for (filter, expected) in [
        (
            MarketFilter {
                offered_resource: Some("crystal".to_string()),
                ..filter.clone()
            },
            0,
        ),
        (
            MarketFilter {
                offered_resource: Some("metal".to_string()),
                wanted_resource: Some("crystal".to_string()),
                min_amount: Some(30_000),
                max_amount: Some(30_000),
                ..filter.clone()
            },
            1,
        ),
        (
            MarketFilter {
                min_amount: Some(30_001),
                ..filter.clone()
            },
            0,
        ),
    ] {
        let (rows, total) = database.market_listings(buyer, &filter).await.unwrap();
        assert_eq!((rows.len(), total), (expected as usize, expected));
    }

    // A listing is no shelter from an attack that is already on its way.
    world
        .stock(world.defender.planet_id, "light_fighter = 5")
        .await;
    let attack = platform_db::FleetLaunchInput {
        user_id: world.defender.id.clone(),
        origin_planet_id: world.defender.planet_id.to_string(),
        target_position: world.attacker.coordinates.2,
        ..world.mission("attack", "attack", "planet", &[("light_fighter", 5)])
    };
    world.launch(attack).await.unwrap();
    conflict(
        database
            .create_market_listing(seller, &offer(&world, "hide"))
            .await,
    );
}

#[tokio::test]
async fn mkt_005_deliveries_are_fleets_but_not_the_players_to_command() {
    let world = market().await;
    let listing = list(&world, "one").await;
    let trade = accept(&world, listing.id).await;
    let goods = trade.goods.unwrap().fleet_id;
    let recalled = world
        .database
        .recall_fleet(&world.attacker.id, world.universe_id, &goods.to_string())
        .await;
    assert!(
        matches!(recalled, Err(FleetWriteError::Invalid(_))),
        "{recalled:?}"
    );
    assert_eq!(world.fleet(&goods.to_string()).await.status, "outbound");

    // They use the slots of their owners and keep them from a vacation.
    world
        .research(&world.attacker, "computer_technology = 0")
        .await;
    let transport = world.mission("slot", "transport", "planet", &[("small_cargo", 1)]);
    assert_eq!(
        world.launch(transport).await.unwrap_err(),
        "FleetSlotsExhausted"
    );
    for player in [&world.attacker, &world.defender] {
        let away = world.database.gameplay_start_vacation(&player.id).await;
        assert!(
            matches!(away, Err(GameplayVacationError::FleetsInFlight(ref fleets)) if fleets.len() == 1),
            "{away:?}"
        );
    }
    for planet_id in [world.attacker.planet_id, world.defender.planet_id] {
        assert!(planet_has_open_trade(&world.client, planet_id)
            .await
            .unwrap());
    }
    land_all(&world).await;
    land_all(&world).await;
    assert!(
        !planet_has_open_trade(&world.client, world.attacker.planet_id)
            .await
            .unwrap()
    );

    // Nobody launches such a fleet by hand.
    world
        .research(&world.attacker, "computer_technology = 9")
        .await;
    for (mission, target) in [
        ("trade", "planet"),
        ("Trade", "planet"),
        ("treasury", "expedition_slot"),
        ("treasury", "planet"),
    ] {
        let mut input = world.mission("by-hand", mission, target, &[("small_cargo", 1)]);
        if target == "expedition_slot" {
            input.target_position = 16;
        }
        let preview = world.database.preview_fleet(input.clone()).await;
        assert!(
            matches!(preview, Err(FleetWriteError::Invalid(ref why)) if why.contains("directly")),
            "{mission}: {preview:?}"
        );
        let launched = world.database.launch_fleet(input).await;
        assert!(
            matches!(launched, Err(FleetWriteError::Invalid(ref why)) if why.contains("directly")),
            "{mission}: {launched:?}"
        );
    }
}

#[tokio::test]
async fn mkt_013_a_ban_ends_listings_and_lets_deliveries_finish() {
    let world = market().await;
    let start = everything(&world).await;
    let running = list(&world, "running").await;
    accept(&world, running.id).await;
    let open = list(&world, "open").await;
    world
        .client
        .execute(
            "UPDATE users SET is_banned = TRUE WHERE id IN ($1, $2)",
            &[&world.attacker.user_id, &world.defender.user_id],
        )
        .await
        .unwrap();
    let blocked = acceptance(&world.outsider, open.id, "buy");
    conflict(
        world
            .database
            .accept_market_listing(world.outsider.user_id, &blocked)
            .await,
    );
    let sweep = world.database.end_due_market_listings().await.unwrap();
    assert_eq!((sweep.cancelled, sweep.expired), (1, 0));
    let ended = seen(&world, open.id).await;
    assert_eq!(
        (ended.status.as_str(), ended.end_reason.as_deref()),
        ("cancelled", Some("seller_unavailable"))
    );
    // The buyer is erased in the middle of the trade.
    erase(&world, &world.defender).await;
    land_all(&world).await;
    land_all(&world).await;
    let trade = seen(&world, running.id).await;
    assert_eq!(
        (trade.status.as_str(), trade.buyer_name),
        ("completed", None)
    );
    assert_eq!(everything(&world).await, start);
    assert_eq!(planet(&world, world.attacker.planet_id).await[3], 100);
}

#[tokio::test]
async fn a_lost_planet_sends_the_goods_to_the_first_planet_or_home() {
    let world = market().await;
    // Today the schema keeps a planet with its owner while any fleet refers to
    // it. The market must not depend on that, so the keys go, in this database.
    let keys = world
        .client
        .query(
            "SELECT format('ALTER TABLE %s DROP CONSTRAINT %I', conrelid::regclass, conname)
             FROM pg_constraint WHERE contype = 'f' AND confrelid = 'planets'::regclass",
            &[],
        )
        .await
        .unwrap();
    for key in keys {
        world.client.batch_execute(key.get(0)).await.unwrap();
    }
    let second = colony(&world, &world.defender).await;
    let start = everything(&world).await;
    let lose = |planet_id: i32| {
        let (client, thief) = (&world.client, world.outsider.user_id);
        async move {
            client
                .execute(
                    "UPDATE planets SET user_id = $2 WHERE id = $1",
                    &[&planet_id, &thief],
                )
                .await
                .unwrap();
        }
    };

    let listing = list(&world, "one").await;
    let trade = accept(&world, listing.id).await;
    lose(world.defender.planet_id).await;
    land(&world, trade.goods.unwrap().fleet_id).await;
    assert_eq!(planet(&world, second).await[0], 30_000, "the other planet");
    land_all(&world).await;
    land_all(&world).await;
    assert_eq!(seen(&world, listing.id).await.status, "completed");
    assert_eq!(planet(&world, second).await[3], 5, "the ships as well");
    assert_eq!(everything(&world).await, start);

    // The buyer pays from the second planet and then has none at all.
    world
        .stock(second, "crystal = 20000, deuterium = 100000")
        .await;
    let start = everything(&world).await;
    let metal = planet(&world, world.attacker.planet_id).await[0];
    let listing = list(&world, "two").await;
    let input = MarketAcceptInput {
        planet_id: second,
        ..acceptance(&world.defender, listing.id, "two")
    };
    let trade = world
        .database
        .accept_market_listing(world.defender.user_id, &input)
        .await
        .unwrap();
    lose(second).await;
    land(&world, trade.payment.unwrap().fleet_id).await;
    land(&world, trade.goods.unwrap().fleet_id).await;
    let ended = seen(&world, listing.id).await;
    assert_eq!(ended.status, "returned");
    assert_eq!(ended.goods.unwrap().delivered, Some(false));
    assert_eq!(ended.payment.unwrap().delivered, Some(true));
    // The seller's fleet lands; the buyer's has nowhere to go and is kept.
    world.make_due().await;
    world.tick().await;
    assert_eq!(
        planet(&world, world.attacker.planet_id).await[0],
        metal - 3_000,
        "all but the fee"
    );
    assert_eq!(everything(&world).await, start);

    // An open listing whose planet is gone cannot be delivered. All of it goes
    // to the seller's first planet.
    let spare = colony(&world, &world.attacker).await;
    let listing = list(&world, "three").await;
    let start = everything(&world).await;
    lose(world.attacker.planet_id).await;
    let input = acceptance(&world.outsider, listing.id, "three");
    assert_eq!(
        world
            .database
            .accept_market_listing(world.outsider.user_id, &input)
            .await,
        Err(MarketError::Gone)
    );
    let ended = seen(&world, listing.id).await;
    assert_eq!(
        (ended.status.as_str(), ended.end_reason.as_deref()),
        ("cancelled", Some("undeliverable"))
    );
    assert_eq!(planet(&world, spare).await[0], 33_000);
    assert_eq!(planet(&world, spare).await[3], 5);
    assert_eq!(everything(&world).await, start);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_and_two_schedulers_deliver_once() {
    let world = market().await;
    let start = everything(&world).await;
    let mut listings = Vec::new();
    for index in 0..4 {
        let listing = list(&world, &format!("l-{index}")).await;
        let input = acceptance(&world.defender, listing.id, &format!("b-{index}"));
        world
            .database
            .accept_market_listing(world.defender.user_id, &input)
            .await
            .unwrap();
        listings.push(listing.id);
    }
    for phase in ["arrival", "return"] {
        world.make_due().await;
        // A worker takes fleets and dies.
        let taken = world
            .database
            .claim_due_fleet_missions("dead-worker", 3, 30)
            .await
            .unwrap();
        // The eight fleets fly to two places, and each place gives one at a time
        // (FLT-027).
        assert_eq!(taken.len(), 2, "{phase}");
        world
            .client
            .execute(
                "UPDATE fleets SET resolution_expires_at = clock_timestamp() - INTERVAL '1 second'
                 WHERE resolution_owner = 'dead-worker'",
                &[],
            )
            .await
            .unwrap();
        // Two new processes, each with connections of its own.
        let mut workers = Vec::new();
        for worker in ["worker-a", "worker-b", "worker-c"] {
            let database: Database = world.db.database();
            workers.push(tokio::spawn(async move {
                database
                    .process_due_fleet_missions(worker, 100, 30)
                    .await
                    .unwrap()
            }));
        }
        for worker in workers {
            assert_eq!(worker.await.unwrap().errors, Vec::<String>::new());
        }
        assert_eq!(everything(&world).await, start, "{phase}");
    }
    for id in listings {
        assert_eq!(seen(&world, id).await.status, "completed");
    }
    assert_eq!(planet(&world, world.attacker.planet_id).await[3], 100);
    assert_eq!(planet(&world, world.defender.planet_id).await[3], 100);
}

#[tokio::test]
async fn a_delivery_that_fails_is_kept_and_shown_to_staff() {
    let world = market().await;
    let start = everything(&world).await;
    let listing = list(&world, "one").await;
    let trade = accept(&world, listing.id).await;
    let goods = trade.goods.unwrap().fleet_id;
    world
        .client
        .batch_execute(
            "CREATE FUNCTION refuse_delivery() RETURNS trigger LANGUAGE plpgsql AS
                 $$ BEGIN RAISE EXCEPTION 'broken on purpose'; END $$;
             CREATE TRIGGER refuse_delivery BEFORE UPDATE OF goods_delivered ON market_listings
                 FOR EACH ROW WHEN (NEW.goods_delivered IS DISTINCT FROM OLD.goods_delivered)
                 EXECUTE FUNCTION refuse_delivery();",
        )
        .await
        .unwrap();
    for attempt in 1..=7 {
        world
            .client
            .execute(
                "UPDATE fleets SET retry_at = NULL, phase_due_at = departed_at WHERE id = $1",
                &[&goods],
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(world.tick().await.errors.len(), 1, "attempt {attempt}");
        let stuck = world.database.stuck_fleets(None).await.unwrap();
        assert_eq!(stuck.len(), usize::from(attempt >= 5), "attempt {attempt}");
        // It waits for its next turn and is in nobody's way.
        let idle = world.tick().await;
        assert_eq!((idle.arrivals, idle.errors.len()), (0, 0));
    }
    let stuck = &world
        .database
        .stuck_fleets(Some(world.universe_id))
        .await
        .unwrap()[0];
    assert_eq!(
        (stuck.fleet_id, stuck.status.as_str(), stuck.failed_attempts),
        (goods, "outbound", 7)
    );
    assert_eq!(stuck.cargo_metal, 30_000);
    assert_eq!(stuck.ships.get("large_cargo"), Some(&5));
    assert_eq!(stuck.market_listing_id, Some(listing.id));
    let wait = world
        .number(&format!(
            "SELECT EXTRACT(EPOCH FROM retry_at - clock_timestamp())::BIGINT
             FROM fleets WHERE id = {goods}"
        ))
        .await;
    assert!((1_800..=3_600).contains(&wait), "{wait}");
    assert_eq!(
        world
            .number(
                "SELECT COUNT(*) FROM admin_notifications
                 WHERE notification_type = 'fleet_resolution_failed'"
            )
            .await,
        1,
        "staff hear once"
    );
    // The other half arrives meanwhile.
    land(&world, trade.payment.unwrap().fleet_id).await;
    assert_eq!(everything(&world).await, start);

    world
        .client
        .batch_execute(
            "DROP TRIGGER refuse_delivery ON market_listings;
             UPDATE fleets SET retry_at = NULL;",
        )
        .await
        .unwrap();
    land_all(&world).await;
    land_all(&world).await;
    assert_eq!(seen(&world, listing.id).await.status, "completed");
    assert!(world.database.stuck_fleets(None).await.unwrap().is_empty());
    assert_eq!(everything(&world).await, start);
}

async fn set_state(database: &Database, universe: i64, next: UniverseState) {
    let notice = LocalizedText::new();
    database
        .change_universe(universe, UniverseChange::State { next, notice }, ADMIN)
        .await
        .expect("change state");
}

#[tokio::test]
async fn uni_006_and_010_maintenance_holds_trades_and_a_merge_keeps_listings() {
    let world = market().await;
    let database = &world.database;
    let source = world.universe_id;
    let start = everything(&world).await;
    let open = list(&world, "open").await;
    let running = list(&world, "running").await;
    accept(&world, running.id).await;

    set_state(database, source, UniverseState::Maintenance).await;
    expire(&world, open.id).await;
    let sweep = database.end_due_market_listings().await.unwrap();
    assert_eq!((sweep.expired, sweep.errors.len()), (0, 0));
    world.make_due().await;
    assert_eq!(world.tick().await.arrivals, 0);
    let refused = database
        .create_market_listing(world.attacker.user_id, &offer(&world, "new"))
        .await;
    let kept = database
        .cancel_market_listing(world.attacker.user_id, open.id)
        .await;
    for refused in [refused, kept] {
        assert!(
            matches!(refused, Err(MarketError::UniverseNotOnline(_))),
            "{refused:?}"
        );
    }
    assert_eq!(everything(&world).await, start);

    // A running trade is two fleets in flight, which stop a merge.
    let target = other_universe(&world).await;
    set_state(database, target, UniverseState::Maintenance).await;
    let plan = database.plan_universe_merge(source, target).await.unwrap();
    assert!(!plan.blockers.is_empty(), "{plan:?}");

    set_state(database, source, UniverseState::Online).await;
    land_all(&world).await;
    land_all(&world).await;
    set_state(database, source, UniverseState::Maintenance).await;
    let plan = database.plan_universe_merge(source, target).await.unwrap();
    assert!(plan.blockers.is_empty(), "{:?}", plan.blockers);
    database
        .merge_universes(source, target, &plan.digest, ADMIN)
        .await
        .expect("merge");
    assert_eq!(everything(&world).await, start);
    set_state(database, target, UniverseState::Online).await;
    // The listing moved with its seller, and still returns what it holds.
    let sweep = database.end_due_market_listings().await.unwrap();
    assert_eq!((sweep.expired, sweep.errors), (1, Vec::new()));
    assert_eq!(seen(&world, open.id).await.status, "expired");
    assert_eq!(seen(&world, running.id).await.status, "completed");
    assert_eq!(everything(&world).await, start);
}

async fn other_universe(world: &World) -> i64 {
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
    set_state(&world.database, id, UniverseState::Online).await;
    // One player there, so that it is a universe in use.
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
    world
        .client
        .execute(
            "UPDATE planets SET metal = 0, crystal = 0, deuterium = 0, metal_mine = 0,
                 crystal_mine = 0, deuterium_synthesizer = 0 WHERE universe_id = $1",
            &[&id],
        )
        .await
        .unwrap();
    id
}

/// The erasure that the privacy worker carries out, unchanged.
async fn erase(world: &World, player: &Player) {
    let key = format!("market-erasure-{}", player.user_id);
    let request = world
        .database
        .create_privacy_request(PrivacyRequestCreateInput {
            universe_id: 1,
            user_id: player.user_id,
            request_type: PrivacyRequestType::Erasure,
            idempotency_key: key,
            request_source: "integration_test".to_string(),
            requester_ip_digest: None,
            encrypted_payload: None,
            erasure_cooling_off_seconds: Some(0),
        })
        .await
        .unwrap();
    for admin in ["PrivacyOne", "PrivacyTwo"] {
        let admin_user_id = world
            .client
            .query_one(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 VALUES ($1::VARCHAR, $1::VARCHAR || '@example.com', '!test!', 1)
                 RETURNING id",
                &[&admin],
            )
            .await
            .unwrap()
            .get(0);
        platform_testkit::grant_staff_role(&world.client, admin_user_id, "superadmin").await;
        world
            .database
            .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                universe_id: 1,
                request_id: request.id,
                admin_user_id,
                decision: PrivacyAdminDecision::Approve,
                reason_code: "market_test".to_string(),
            })
            .await
            .unwrap();
    }
    let job = world
        .database
        .claim_privacy_jobs("market-worker", Some(1), 1, 60)
        .await
        .unwrap()[0]
        .id;
    let evidence = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
    world
        .database
        .complete_privacy_erasure_job(job, "market-worker", &evidence)
        .await
        .unwrap();
}

#[tokio::test]
async fn auto_match_respects_blocks_exact_amounts_and_escrow_under_stale_review() {
    use platform_db::{BlockScope, BlockTarget, MarketMatchReview};
    let world = market().await;
    let before = everything(&world).await;
    let listed = list(&world, "sell").await;
    let buyer = world.defender.user_id;
    let mut buy = MarketListingInput {
        command_id: "reciprocal".into(),
        planet_id: world.defender.planet_id,
        offered_resource: "crystal".into(),
        offered_amount: 20_001,
        wanted_resource: "metal".into(),
        wanted_amount: 30_000,
        ships: SHIPS,
    };
    let market = &world.database;
    let different = market.auto_match_market(buyer, &buy, None).await.unwrap();
    assert_eq!(different.seller_id, buyer);
    buy.offered_amount = 20_000;
    let matched = market.auto_match_market(buyer, &buy, None).await.unwrap();
    assert_eq!(matched.id, listed.id);
    assert_eq!(matched.buyer_id, Some(buyer));
    let (max_fee, max_fuel) = matched.match_costs(buyer);
    assert!(max_fuel > 0);
    let mut review = MarketMatchReview {
        expected_listing_id: listed.id,
        max_fee,
        max_fuel: max_fuel - 1,
    };
    assert!(matches!(
        market.auto_match_market(buyer, &buy, Some(review)).await,
        Err(MarketError::Conflict(_))
    ));
    assert_eq!(everything(&world).await, before);
    assert_eq!(seen(&world, listed.id).await.status, "open");
    market
        .block_player(
            world.attacker.user_id,
            BlockTarget::Id(buyer),
            BlockScope::All,
            None,
        )
        .await
        .unwrap();
    review.max_fuel = max_fuel;
    assert!(matches!(
        market.auto_match_market(buyer, &buy, Some(review)).await,
        Err(MarketError::Conflict(_))
    ));
    assert_eq!(
        market
            .auto_match_market(buyer, &buy, None)
            .await
            .unwrap()
            .seller_id,
        buyer
    );
    assert_eq!(everything(&world).await, before);
    assert_eq!(seen(&world, listed.id).await.status, "open");
}
