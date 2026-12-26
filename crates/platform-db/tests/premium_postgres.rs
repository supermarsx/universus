//! Dark Matter and what it buys: the ledger, boosters, officers, resource
//! packs and gifts (PAY-007, PRM-004 to PRM-010, ECO-008).

mod fleet_support;
mod payment_support;

use fleet_support::World;
use game_universe::{LocalizedText, UniverseState};
use payment_support::{balance, futures_join, sign_up};
use platform_db::{
    premium_bonuses, Database, GameplayQueueInput, GameplayWriteError, PremiumPurchaseInput,
    PremiumShopError, UniverseActor, UniverseChange, UniverseCreateInput, UniverseMergePhase,
};
use platform_testkit::TestDatabase;
use serde_json::Value;
use tokio_postgres::Client;

const START: i64 = 1_500;
const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};

struct Shopper {
    db: TestDatabase,
    client: Client,
    database: Database,
    user_id: i32,
    planet_id: i32,
}

impl Shopper {
    /// A player with a mine, energy, storage and `dark_matter`.
    async fn open(dark_matter: i64) -> Self {
        let db = TestDatabase::create().await;
        let client = db.client().await;
        let database = db.database();
        let (user_id, _) = sign_up(&database, &client, "Shopper").await;
        give(&client, user_id, dark_matter - START).await;
        client
            .execute(
                "UPDATE planets SET metal_mine = 10, solar_plant = 20, metal_storage = 15,
                        crystal_storage = 15, deuterium_tank = 15, metal = 0, crystal = 0,
                        deuterium = 0, last_resource_update = clock_timestamp()
                 WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .unwrap();
        let planet_id = client
            .query_one("SELECT id FROM planets WHERE user_id = $1", &[&user_id])
            .await
            .unwrap()
            .get(0);
        Self {
            db,
            client,
            database,
            user_id,
            planet_id,
        }
    }

    async fn buy(&self, command: &str, code: &str) -> Result<Value, PremiumShopError> {
        let price = self
            .client
            .query_one("SELECT price FROM premium_items WHERE code = $1", &[&code])
            .await
            .unwrap()
            .get(0);
        self.database
            .buy_premium_item(
                self.user_id,
                &PremiumPurchaseInput {
                    planet_id: code.starts_with("pack-").then_some(self.planet_id),
                    ..order(command, code, price)
                },
            )
            .await
    }

    /// Lets time pass for everything that production and effects depend on.
    async fn hours_pass(&self, hours: i32) {
        let past = |column: &str| format!("{column} = {column} - INTERVAL '{hours} hours'");
        self.client
            .batch_execute(&format!(
                "UPDATE planets SET {};
                 UPDATE gameplay_modifiers SET {}, {};
                 UPDATE premium_effects SET {}, {};
                 UPDATE premium_purchases SET {};",
                past("last_resource_update"),
                past("starts_at"),
                past("ends_at"),
                past("starts_at"),
                past("ends_at"),
                past("created_at"),
            ))
            .await
            .unwrap();
    }

    /// Reads the planet, as the player does.
    async fn metal(&self) -> f64 {
        self.database
            .gameplay_planet_for_user(&self.user_id.to_string(), &self.planet_id.to_string())
            .await
            .unwrap()
            .unwrap()
            .metal as f64
    }

    async fn empty(&self) {
        self.client
            .batch_execute(
                "UPDATE planets SET metal = 0, metal_production_remainder = 0,
                        last_resource_update = clock_timestamp()",
            )
            .await
            .unwrap();
    }

    /// What the mine makes in an hour without any booster.
    async fn mine(&self) -> f64 {
        self.hours_pass(100).await;
        let made = self.metal().await / 100.0 - BASE;
        self.empty().await;
        assert!(made > 100.0, "{made}");
        made
    }
}

/// Income of a planet without mines. Boosters do not act on it.
const BASE: f64 = 30.0;

fn near(actual: f64, expected: f64) {
    // Rounding of the rates, and the seconds that the test takes.
    assert!(
        (actual - expected).abs() <= 5.0 + expected / 5_000.0,
        "{actual} is not {expected}"
    );
}

fn order(command: &str, code: &str, price: i32) -> PremiumPurchaseInput {
    PremiumPurchaseInput {
        command_id: command.to_string(),
        item_code: code.to_string(),
        price,
        planet_id: None,
        gift_to: None,
    }
}

async fn give(client: &Client, user_id: i32, amount: i64) {
    if amount != 0 {
        client
            .execute(
                "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
                 SELECT universe_id, id, $2::BIGINT::INTEGER, 0, 'test' FROM users WHERE id = $1",
                &[&user_id, &amount],
            )
            .await
            .unwrap();
    }
}

/// ECO-008: 20% for exactly the time paid for, not before and not after, for a
/// player who never looks in between.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_booster_acts_for_its_time_only() {
    let shop = Shopper::open(10_000).await;
    let mine = shop.mine().await;

    shop.hours_pass(10).await;
    shop.buy("command-1", "booster-production-silver")
        .await
        .unwrap();
    let shown = shop
        .database
        .gameplay_resource_projection_for_user(
            &shop.user_id.to_string(),
            &shop.planet_id.to_string(),
        )
        .await
        .unwrap()
        .unwrap()
        .metal_per_hour as f64;
    assert!((shown - (BASE + mine * 1.2)).abs() <= 2.0, "{shown}");
    near(shop.metal().await, 10.0 * (BASE + mine));

    shop.empty().await;
    shop.hours_pass(100).await;
    near(
        shop.metal().await,
        100.0 * BASE + mine * (72.0 * 1.2 + 28.0),
    );
    assert!(shop
        .database
        .premium_shop(shop.user_id)
        .await
        .unwrap()
        .effects
        .is_empty());
}

/// PRM-005: the same one again lasts longer, a stronger one counts instead,
/// and a weaker one that would do nothing is not sold.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boosters_of_one_group_do_not_add_up() {
    let shop = Shopper::open(20_000).await;
    let mine = shop.mine().await;
    shop.buy("command-1", "booster-production-silver")
        .await
        .unwrap();
    shop.buy("command-2", "booster-production-silver")
        .await
        .unwrap();
    // 24 hours of 10% end long before the 144 of 20%.
    assert_eq!(
        shop.buy("command-3", "booster-production-bronze").await,
        Err(PremiumShopError::Conflict("no_effect"))
    );
    shop.hours_pass(24).await;
    // 30% for 168 hours, which is longer than what is left of the silver ones.
    shop.buy("command-4", "booster-production-gold")
        .await
        .unwrap();
    // The officer is another group and adds 10%.
    shop.buy("command-5", "officer-geologist").await.unwrap();
    shop.hours_pass(200).await;
    near(
        shop.metal().await,
        224.0 * BASE + mine * (24.0 * 1.2 + 168.0 * 1.4 + 32.0),
    );
    assert_eq!(
        balance(&shop.client, shop.user_id).await,
        20_000 - 2 * 1_200 - 3_000 - 5_000
    );
}

/// PAY-019: funds for one of two.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_purchases_at_once_with_funds_for_one() {
    let shop = Shopper::open(1_500).await;
    for round in 0..5 {
        let (first, second) = (
            format!("command-{round}-first"),
            format!("command-{round}-second"),
        );
        let (one, other) = tokio::join!(
            shop.buy(&first, "booster-research"),
            shop.buy(&second, "booster-building")
        );
        assert_eq!(
            [&one, &other]
                .iter()
                .filter(|result| matches!(
                    result,
                    Err(PremiumShopError::InsufficientFunds {
                        balance: 500,
                        price: 1_000
                    })
                ))
                .count(),
            1,
            "{one:?} {other:?}"
        );
        assert!(one.is_ok() != other.is_ok());
        assert_eq!(balance(&shop.client, shop.user_id).await, 500);
        give(&shop.client, shop.user_id, 1_000).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_purchase_sent_twice_is_paid_once() {
    let shop = Shopper::open(10_000).await;
    let (first, second) = tokio::join!(
        shop.buy("command-1", "booster-research"),
        shop.buy("command-1", "booster-research")
    );
    assert_eq!(first.unwrap(), second.unwrap());
    assert_eq!(balance(&shop.client, shop.user_id).await, 9_000);
    assert_eq!(
        shop.buy("command-1", "booster-building").await,
        Err(PremiumShopError::Conflict("command_id_reused"))
    );
    assert_eq!(
        shop.database
            .buy_premium_item(shop.user_id, &order("command-2", "booster-research", 1))
            .await,
        Err(PremiumShopError::Conflict("price_changed"))
    );
    // Staff took it off the shelf.
    shop.client
        .batch_execute("UPDATE premium_items SET active = FALSE WHERE code = 'officer-admiral'")
        .await
        .unwrap();
    assert_eq!(
        shop.buy("command-3", "officer-admiral").await,
        Err(PremiumShopError::NotFound("item"))
    );
    shop.client
        .batch_execute("UPDATE users SET email_verified = FALSE")
        .await
        .unwrap();
    assert_eq!(
        shop.buy("command-4", "booster-building").await,
        Err(PremiumShopError::EmailUnverified)
    );
    assert_eq!(balance(&shop.client, shop.user_id).await, 9_000);
}

/// PRM-008.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resource_pack_once_a_day() {
    let shop = Shopper::open(10_000).await;
    let before = shop.metal().await;
    shop.buy("command-1", "pack-starter").await.unwrap();
    assert!((shop.metal().await - before - 50_000.0).abs() <= 5.0);
    assert_eq!(
        shop.buy("command-2", "pack-starter").await,
        Err(PremiumShopError::Conflict("once_per_day"))
    );
    assert_eq!(balance(&shop.client, shop.user_id).await, 9_000);
    shop.hours_pass(25).await;
    shop.buy("command-3", "pack-starter").await.unwrap();
    // Not to a planet of somebody else.
    let (stranger, _) = sign_up(&shop.database, &shop.client, "Stranger").await;
    let refused = shop
        .database
        .buy_premium_item(
            stranger,
            &PremiumPurchaseInput {
                planet_id: Some(shop.planet_id),
                ..order("command-4", "pack-starter", 1_000)
            },
        )
        .await;
    assert!(
        matches!(refused, Err(PremiumShopError::NotFound(_))),
        "{refused:?}"
    );
}

/// UNI-010: nothing is delivered to a planet while a merge is announced. What
/// was bought before is still answered, and what stays with the player is sold.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_resource_pack_while_a_merge_is_announced() {
    let shop = Shopper::open(10_000).await;
    let bought = shop.buy("command-1", "pack-starter").await.unwrap();
    shop.hours_pass(25).await;
    shop.client
        .batch_execute(
            "UPDATE universes SET landing_until = now() + INTERVAL '2 hours',
                 landing_notice = '{\"en-US\": \"Soon\"}'",
        )
        .await
        .unwrap();
    let before = shop.metal().await;
    let refused = shop.buy("command-2", "pack-starter").await;
    let Err(PremiumShopError::UniverseMerging(merge)) = refused else {
        panic!("{refused:?}");
    };
    assert!(merge.until_unix > 0);
    assert!((shop.metal().await - before).abs() <= 5.0);
    assert_eq!(balance(&shop.client, shop.user_id).await, 9_000);
    assert_eq!(shop.buy("command-1", "pack-starter").await, Ok(bought));
    shop.buy("command-3", "booster-research").await.unwrap();
}

/// PRM-010: two more waiting building orders, while the officer is there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_commander_makes_the_building_queue_longer() {
    let shop = Shopper::open(10_000).await;
    let fill = |names: &'static [&'static str]| {
        let shop = &shop;
        async move {
            let mut accepted = 0;
            for name in names {
                let result = shop
                    .database
                    .gameplay_enqueue_building(&GameplayQueueInput {
                        user_id: shop.user_id.to_string(),
                        planet_id: shop.planet_id.to_string(),
                        item_type: name.to_string(),
                        target_level: Some(1),
                        quantity: None,
                        metal_cost: 0,
                        crystal_cost: 0,
                        deuterium_cost: 0,
                        energy_required: 0,
                        duration_seconds: 10_000,
                    })
                    .await;
                match result {
                    Ok(_) => accepted += 1,
                    Err(GameplayWriteError::QueueBusy | GameplayWriteError::Conflict(_)) => {}
                    Err(other) => panic!("{other:?}"),
                }
            }
            accepted
        }
    };
    const NAMES: &[&str] = &[
        "crystal_mine",
        "deuterium_synthesizer",
        "robotics_factory",
        "research_lab",
        "fusion_reactor",
        "missile_silo",
        "alliance_depot",
        "space_dock",
        "shipyard",
        "nanite_factory",
        "terraformer",
    ];
    shop.client
        .batch_execute(
            "UPDATE config_parameters SET current_value = '3'
             WHERE parameter_key = 'buildings.max_queue_size'",
        )
        .await
        .unwrap();
    assert_eq!(fill(NAMES).await, 3);
    shop.client
        .batch_execute("DELETE FROM construction_queue")
        .await
        .unwrap();
    shop.buy("command-1", "officer-commander").await.unwrap();
    assert_eq!(fill(NAMES).await, 5);
    assert_eq!(
        premium_bonuses(&shop.client, shop.user_id)
            .await
            .unwrap()
            .building_queue,
        2
    );
    shop.hours_pass(169).await;
    assert_eq!(
        premium_bonuses(&shop.client, shop.user_id)
            .await
            .unwrap()
            .building_queue,
        0
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gifts_are_accepted_declined_or_returned() {
    let shop = Shopper::open(10_000).await;
    let (friend, _) = sign_up(&shop.database, &shop.client, "Friend").await;
    let send = |command: &'static str| {
        let shop = &shop;
        async move {
            shop.database
                .buy_premium_item(
                    shop.user_id,
                    &PremiumPurchaseInput {
                        gift_to: Some("Friend".to_string()),
                        ..order(command, "booster-production-silver", 1_200)
                    },
                )
                .await
                .unwrap()["giftId"]
                .as_i64()
                .unwrap()
        }
    };
    let (accepted, declined, forgotten) = (
        send("command-1").await,
        send("command-2").await,
        send("command-3").await,
    );
    assert_eq!(balance(&shop.client, shop.user_id).await, 10_000 - 3_600);
    // Only the recipient decides, once.
    assert!(shop
        .database
        .answer_premium_gift(shop.user_id, accepted, true)
        .await
        .is_err());
    let (one, other) = tokio::join!(
        shop.database.answer_premium_gift(friend, accepted, true),
        shop.database.answer_premium_gift(friend, accepted, true)
    );
    // The second click changes nothing: there is one effect.
    assert!(one.is_ok() && other.is_ok(), "{one:?} {other:?}");
    assert_eq!(
        shop.database
            .premium_shop(friend)
            .await
            .unwrap()
            .effects
            .len(),
        1
    );
    shop.database
        .answer_premium_gift(friend, declined, false)
        .await
        .unwrap();
    assert_eq!(balance(&shop.client, shop.user_id).await, 10_000 - 2_400);
    assert_eq!(shop.database.return_expired_gifts(10).await.unwrap(), 0);
    shop.client
        .execute(
            "UPDATE premium_gifts SET expires_at = now() - INTERVAL '1 second' WHERE id = $1",
            &[&forgotten],
        )
        .await
        .unwrap();
    assert_eq!(
        shop.database
            .answer_premium_gift(friend, forgotten, true)
            .await,
        Err(PremiumShopError::Conflict("gift_closed"))
    );
    assert_eq!(shop.database.return_expired_gifts(10).await.unwrap(), 1);
    assert_eq!(shop.database.return_expired_gifts(10).await.unwrap(), 0);
    assert_eq!(balance(&shop.client, shop.user_id).await, 10_000 - 1_200);
    assert_eq!(balance(&shop.client, friend).await, START);
}

/// PAY-007: the database itself keeps balance and entries together.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_but_an_entry_changes_a_balance() {
    let shop = Shopper::open(START).await;
    // The new player's own entry.
    assert_eq!(balance(&shop.client, shop.user_id).await, START);
    let (service, connection) =
        tokio_postgres::connect(&shop.db.connection_url(), tokio_postgres::NoTls)
            .await
            .unwrap();
    tokio::spawn(connection);
    for client in [&shop.client, &service] {
        for statement in [
            "UPDATE users SET dark_matter = dark_matter + 1",
            "UPDATE dark_matter_ledger SET amount = 5",
            "DELETE FROM dark_matter_ledger",
            "INSERT INTO users (username, email, password_hash, universe_id, dark_matter)
             VALUES ('Rich', 'rich@example.test', 'x', 1, 9)",
        ] {
            assert!(
                client.batch_execute(statement).await.is_err(),
                "{statement}"
            );
        }
    }
    // Many at once stay in one order.
    let entries = (0..20).map(|_| {
        let shop = &shop;
        async move { give(&shop.db.client().await, shop.user_id, 7).await }
    });
    futures_join(entries).await;
    assert_eq!(balance(&shop.client, shop.user_id).await, START + 140);
    let origins: Vec<_> = shop
        .database
        .dark_matter_entries(shop.user_id, None, 100)
        .await
        .unwrap()
        .into_iter()
        .map(|entry| entry.kind)
        .collect();
    assert_eq!(origins.len(), 21);
    assert_eq!(origins.last().unwrap(), "registration");
}

/// What an expedition finds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expedition_adds_an_entry() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "large_cargo = 100")
        .await;
    world.research(&world.attacker, "astrophysics = 1").await;
    world
        .setting(
            "fleet.expedition_outcomes",
            r#"{"nothing":0,"metal":0,"darkMatter":100,"shipLoss":0}"#,
        )
        .await;
    let (galaxy, system, _) = world.attacker.coordinates;
    let mut input = world.mission(
        "find",
        "expedition",
        "expedition_slot",
        &[("large_cargo", 100)],
    );
    (
        input.target_galaxy,
        input.target_system,
        input.target_position,
    ) = (galaxy, system, 16);
    world.launch(input).await.unwrap();
    world.make_due().await;
    for _ in 0..3 {
        world.tick().await;
    }
    let found = balance(&world.client, world.attacker.user_id).await;
    assert!(found > START, "{found}");
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM dark_matter_ledger WHERE kind = 'expedition'")
            .await,
        1
    );
}

/// The steps run on a database that is already at the newest step, where
/// players have balances that no entry explains.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_existing_shard_gets_opening_entries() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(163).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash, universe_id, dark_matter)
             VALUES ('Old', 'old@example.test', 'x', 1, 4321),
                    ('Partly', 'partly@example.test', 'x', 1, 900),
                    ('Poor', 'poor@example.test', 'x', 1, 0);
             INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
             SELECT 1, id, 200, 900, 'adjustment' FROM users WHERE username = 'Partly'",
        )
        .await
        .unwrap();
    db.migrate().await;
    for (name, expected, entries) in [
        ("Old", 4_321_i64, 1_i64),
        ("Partly", 900, 2),
        ("Poor", 0, 0),
    ] {
        let row = client
            .query_one(
                "SELECT dark_matter::BIGINT,
                        (SELECT COALESCE(SUM(amount), 0) FROM dark_matter_ledger
                         WHERE user_id = users.id)::BIGINT,
                        (SELECT COUNT(*) FROM dark_matter_ledger WHERE user_id = users.id)
                 FROM users WHERE username = $1",
                &[&name],
            )
            .await
            .unwrap();
        assert_eq!(
            (row.get(0), row.get(1), row.get(2)),
            (expected, expected, entries),
            "{name}"
        );
    }
}

/// The same steps after all others, as on a shard that is in use today.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_steps_also_run_after_the_newer_ones() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .batch_execute(
            "DROP TABLE premium_gifts, premium_effects, premium_purchases, premium_items,
                 payment_reports, payment_differences, payment_reconciliations, payment_refunds,
                 payment_events, payment_orders, payment_settings, payment_limits,
                 payment_pack_prices, payment_packs CASCADE;
             DROP FUNCTION dark_matter_ledger_prepare, dark_matter_ledger_apply,
                 dark_matter_ledger_keep, users_dark_matter_only_by_ledger CASCADE;
             DROP INDEX dark_matter_ledger_once;
             ALTER TABLE dark_matter_ledger DROP COLUMN reference;
             GRANT UPDATE, DELETE ON dark_matter_ledger TO universus_app;
             INSERT INTO users (username, email, password_hash, universe_id, dark_matter)
             VALUES ('Old', 'old@example.test', 'x', 1, 4321);
             DELETE FROM universus_schema_migrations WHERE version BETWEEN 164 AND 168;",
        )
        .await
        .unwrap();
    db.migrate().await;
    let old = client
        .query_one("SELECT id FROM users WHERE username = 'Old'", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(balance(&client, old).await, 4_321);
    merge_with_money(&db, &client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_of_universes_takes_the_money_along() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    merge_with_money(&db, &client).await;
}

async fn merge_with_money(db: &TestDatabase, client: &Client) {
    let database = db.database();
    let state = |id, next| {
        let database = database.clone();
        async move {
            let notice = LocalizedText::new();
            database
                .change_universe(id, UniverseChange::State { next, notice }, ADMIN)
                .await
                .expect("change state");
        }
    };
    let mut universes = Vec::new();
    for name in ["Source", "Target"] {
        let id = database
            .create_universe(
                UniverseCreateInput {
                    name: name.to_string(),
                    speed: 1,
                    registration_open: true,
                    seed: Some(42),
                },
                ADMIN,
            )
            .await
            .expect("create universe")
            .id;
        state(id, UniverseState::Online).await;
        universes.push(id);
    }
    let (source, target) = (universes[0], universes[1]);
    client
        .batch_execute(&format!(
            "INSERT INTO users (username, email, password_hash, universe_id)
             SELECT 'm{source}_' || i, 'm' || i || '@example.test', 'x', {source}
             FROM generate_series(1, 5) AS i;
             INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
             SELECT universe_id, id, 1000 + id, 0, 'registration' FROM users
             WHERE universe_id = {source};
             INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
             SELECT universe_id, id, -2000, 0, 'purchase_refund' FROM users
             WHERE universe_id = {source};
             INSERT INTO payment_orders
                 (universe_id, shard_id, user_id, command_id, reference, provider, mode,
                  pack_code, dark_matter, amount_minor, currency, country, status, record)
             SELECT universe_id, 's', id, 'command-' || id, 'u{source}-' || lpad(id::TEXT, 24, '0'),
                    'stripe', 'test', 'dm-500', 500, 299, 'USD', 'PT', 'paid', '{{}}'
             FROM users WHERE universe_id = {source};"
        ))
        .await
        .unwrap_or_else(|error| panic!("{error:?}"));
    for id in [source, target] {
        state(id, UniverseState::Maintenance).await;
    }
    let plan = database.plan_universe_merge(source, target).await.unwrap();
    database
        .start_universe_merge(source, target, &plan.digest, ADMIN)
        .await
        .unwrap();
    for _ in 0..500 {
        database.advance_universe_merge().await.unwrap();
        let progress = database
            .universe_merge_progress(source)
            .await
            .unwrap()
            .unwrap();
        if progress.phase == UniverseMergePhase::Done {
            break;
        }
    }
    for table in ["users", "dark_matter_ledger", "payment_orders"] {
        let row = client
            .query_one(
                &format!(
                    "SELECT COUNT(*) FILTER (WHERE universe_id = $1),
                            COUNT(*) FILTER (WHERE universe_id = $2) FROM {table}"
                ),
                &[&source, &target],
            )
            .await
            .unwrap();
        let expected = if table == "dark_matter_ledger" {
            10_i64
        } else {
            5
        };
        assert_eq!((row.get(0), row.get(1)), (0_i64, expected), "{table}");
    }
    let players = client
        .query("SELECT id FROM users WHERE universe_id = $1", &[&target])
        .await
        .unwrap();
    for player in players {
        let id: i32 = player.get(0);
        assert_eq!(balance(client, id).await, i64::from(id) - 1_000);
        // And the ledger goes on in the new universe.
        give(client, id, 5).await;
        assert_eq!(balance(client, id).await, i64::from(id) - 995);
    }
}

#[tokio::test]
async fn a_full_discount_and_missing_session_cannot_bypass_purchase_protection() {
    let shop = Shopper::open(START).await;
    shop.client.batch_execute(
        "UPDATE config_parameters SET current_value='true' WHERE parameter_key='auth.require_2fa_for_purchases';
         INSERT INTO promotion_codes (code, starts_at, ends_at, kind, area, percent, allow_free)
         VALUES ('FREE', now(), now()+interval '1 day', 'percent', 'shop', 100, true)"
    ).await.unwrap();
    let input = PremiumPurchaseInput {
        planet_id: Some(shop.planet_id),
        ..order("command-1", "pack-starter", 0)
    };
    let buy = || {
        shop.database
            .buy_premium_item_with_code(shop.user_id, &input, Some("FREE"))
    };
    assert_eq!(
        buy().await,
        Err(PremiumShopError::Conflict("purchase_2fa_required"))
    );
    shop.client.batch_execute("UPDATE config_parameters SET current_value='false' WHERE parameter_key='auth.require_2fa_for_purchases'").await.unwrap();
    assert_eq!(buy().await.unwrap()["paid"], 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paid_boosts_follow_effective_policy_even_for_gifts() {
    let shop = Shopper::open(10_000).await;
    let (friend, _) = sign_up(&shop.database, &shop.client, "Friend").await;
    let gift = |command| PremiumPurchaseInput {
        gift_to: Some("Friend".to_string()),
        ..order(command, "booster-production-silver", 1_200)
    };
    let sent = shop
        .database
        .buy_premium_item(shop.user_id, &gift("command-1"))
        .await
        .unwrap();
    let id = sent["giftId"].as_i64().unwrap();
    shop.client.batch_execute("UPDATE config_parameters SET current_value='none' WHERE parameter_key = 'gameplay.paid_boosts'").await.unwrap();
    assert!(shop
        .database
        .premium_shop(shop.user_id)
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        sent,
        shop.database
            .buy_premium_item(shop.user_id, &gift("command-1"))
            .await
            .unwrap()
    );
    for result in [
        shop.database
            .buy_premium_item(shop.user_id, &gift("command-2"))
            .await,
        shop.database.answer_premium_gift(friend, id, true).await,
        shop.buy("command-3", "booster-building").await,
        shop.buy("command-4", "officer-admiral").await,
        shop.buy("command-5", "pack-starter").await,
    ] {
        assert!(
            matches!(
                result,
                Err(PremiumShopError::Conflict("paid_boosts_disabled"))
            ),
            "{result:?}"
        );
    }
    shop.database
        .answer_premium_gift(friend, id, false)
        .await
        .unwrap();
    assert_eq!(balance(&shop.client, shop.user_id).await, 10_000);
    for (policy, categories) in [
        ("officers", vec!["officer"]),
        ("boosters", vec!["booster"]),
        ("no_packs", vec!["booster", "officer"]),
        ("all", vec!["booster", "officer", "resource_pack"]),
    ] {
        shop.client.execute("UPDATE universes SET game_settings = game_settings || jsonb_build_object('gameplay.paid_boosts', $1::text) WHERE id = 1", &[&policy]).await.unwrap();
        let view = shop.database.premium_shop(shop.user_id).await.unwrap();
        assert_eq!(view.paid_boosts, policy);
        let mut found: Vec<_> = view.items.iter().map(|item| item.category.key()).collect();
        found.sort_unstable();
        found.dedup();
        assert_eq!(found, categories);
    }
}
