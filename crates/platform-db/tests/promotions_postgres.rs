//! Codes, sales, cosmetics and the Matrix (COS-001 to COS-012).

mod payment_support;

use adapter_provider_payments::Provider;
use game_universe::{LocalizedText, UniverseState};
use payment_support::{balance, futures_join, order_input, sign_up, Shop, SITE};
use platform_db::{
    premium_bonuses, CosmeticPurchaseInput, Database, PaymentCheckout, PaymentOrderDiscount,
    PremiumBonuses, PremiumPurchaseInput, PremiumShopError, PurchaseError, SaleTarget,
    UniverseActor, UniverseChange, UniverseCreateInput, UniverseMergePhase,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;

const START: i64 = 1_500;
const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};

struct Bazaar {
    db: TestDatabase,
    client: Client,
    database: Database,
}

fn refused(code: &'static str) -> PremiumShopError {
    PremiumShopError::Conflict(code)
}

impl Bazaar {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        Self {
            client: db.client().await,
            database: db.database(),
            db,
        }
    }

    async fn player(&self, name: &str) -> i32 {
        sign_up(&self.database, &self.client, name).await.0
    }

    async fn players(&self, count: usize) -> Vec<i32> {
        let mut players = Vec::new();
        for number in 0..count {
            players.push(self.player(&format!("Player{number}")).await);
        }
        players
    }

    async fn sql(&self, sql: &str) {
        self.client
            .batch_execute(sql)
            .await
            .unwrap_or_else(|error| panic!("{sql}: {error:?}"));
    }

    async fn number(&self, sql: &str) -> i64 {
        self.client.query_one(sql, &[]).await.unwrap().get(0)
    }

    /// A code that is open now, with these columns set.
    async fn code(&self, code: &str, columns: &str, values: &str) {
        self.sql(&format!(
            "INSERT INTO promotion_codes (code, starts_at, ends_at, {columns})
             VALUES ('{code}', now() - INTERVAL '1 hour', now() + INTERVAL '1 hour', {values})"
        ))
        .await;
    }

    async fn sale(&self, target: &str, code: &str, price: i64, stock: Option<i32>) -> i64 {
        let stock = stock.map_or("NULL".to_string(), |stock| stock.to_string());
        self.number(&format!(
            "INSERT INTO shop_sales (target_kind, target_code, price, starts_at, ends_at, stock)
             VALUES ('{target}', '{code}', {price}, now() - INTERVAL '1 hour',
                     now() + INTERVAL '1 hour', {stock}) RETURNING id"
        ))
        .await
    }

    async fn give(&self, user_id: i32, amount: i64) {
        self.sql(&format!(
            "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
             SELECT universe_id, id, {amount}, 0, 'test' FROM users WHERE id = {user_id}"
        ))
        .await;
    }

    async fn buy(
        &self,
        user_id: i32,
        command: &str,
        cosmetic: &str,
        price: i32,
        code: Option<&str>,
    ) -> Result<Value, PremiumShopError> {
        buy(&self.database, user_id, command, cosmetic, price, code).await
    }

    async fn owns(&self, user_id: i32) -> Vec<String> {
        self.database
            .owned_cosmetics(user_id)
            .await
            .unwrap()
            .into_iter()
            .map(|owned| owned.cosmetic.code)
            .collect()
    }

    async fn seen(&self, viewer: i32, player: i32) -> Vec<String> {
        self.database
            .worn_cosmetics(viewer, &[player])
            .await
            .unwrap()
            .into_iter()
            .map(|worn| worn.code)
            .collect()
    }

    async fn redeem(
        &self,
        user_id: i32,
        command: &str,
        code: &str,
    ) -> Result<Value, PremiumShopError> {
        self.database
            .redeem_promotion_code(user_id, command, code)
            .await
    }

    async fn points(&self, user_id: i32) -> i64 {
        self.database.matrix_progress(user_id).await.unwrap().points
    }

    async fn forget_attempts(&self) {
        self.sql("DELETE FROM promotion_attempts").await;
    }
}

async fn buy(
    database: &Database,
    user_id: i32,
    command: &str,
    cosmetic: &str,
    price: i32,
    code: Option<&str>,
) -> Result<Value, PremiumShopError> {
    database
        .buy_cosmetic(
            user_id,
            &CosmeticPurchaseInput {
                command_id: command.to_string(),
                code: cosmetic.to_string(),
                price,
                promo_code: code.map(str::to_string),
            },
        )
        .await
}

fn item(command: &str, code: &str, price: i32) -> PremiumPurchaseInput {
    PremiumPurchaseInput {
        command_id: command.to_string(),
        item_code: code.to_string(),
        price,
        planet_id: None,
        gift_to: None,
    }
}

/// COS-005. A code that is switched off or not open yet looks unknown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codes_that_cannot_be_used_are_refused() {
    let bazaar = Bazaar::open().await;
    let (one, other) = (bazaar.player("One").await, bazaar.player("Other").await);
    for code in ["OPEN", "SWITCHED-OFF", "TOO-EARLY", "TOO-LATE"] {
        bazaar
            .code(code, "kind, amount, max_uses", "'dark_matter', 100, 1")
            .await;
    }
    bazaar
        .sql(
            "UPDATE promotion_codes SET active = FALSE WHERE code = 'SWITCHED-OFF';
             UPDATE promotion_codes SET starts_at = now() + INTERVAL '1 minute'
             WHERE code = 'TOO-EARLY';
             UPDATE promotion_codes SET ends_at = now() - INTERVAL '1 second'
             WHERE code = 'TOO-LATE';",
        )
        .await;
    for code in [
        "NOBODY-KNOWS",
        "SWITCHED-OFF",
        "TOO-EARLY",
        "",
        "a b'; --",
        "é€",
    ] {
        for result in [
            bazaar.redeem(one, "command-1", code).await,
            bazaar.database.check_promotion_code(one, code).await,
            bazaar
                .buy(one, "command-1", "comet-avatar", 300, Some(code))
                .await,
        ] {
            assert_eq!(result, Err(refused("code_unknown")), "{code}");
        }
        bazaar.forget_attempts().await;
    }
    assert_eq!(
        bazaar.redeem(one, "command-1", "TOO-LATE").await,
        Err(refused("code_expired"))
    );
    let checked = bazaar
        .database
        .check_promotion_code(one, "open")
        .await
        .unwrap();
    assert_eq!(
        checked["reward"],
        json!({"type": "dark_matter", "amount": 100})
    );
    assert_eq!(balance(&bazaar.client, one).await, START, "only checked");

    let first = bazaar.redeem(one, "command-1", " open ").await.unwrap();
    // The same request again.
    assert_eq!(bazaar.redeem(one, "command-1", "OPEN").await, Ok(first));
    assert_eq!(
        bazaar.redeem(one, "command-1", "TOO-LATE").await,
        Err(refused("command_id_reused"))
    );
    assert_eq!(balance(&bazaar.client, one).await, START + 100);
    assert_eq!(
        bazaar.redeem(one, "command-2", "OPEN").await,
        Err(refused("code_already_used"))
    );
    assert_eq!(
        bazaar.redeem(other, "command-1", "OPEN").await,
        Err(refused("code_used_up"))
    );
    assert_eq!(balance(&bazaar.client, other).await, START);

    bazaar
        .code("CHEAPER", "kind, area, percent", "'percent', 'shop', 10")
        .await;
    assert_eq!(
        bazaar.redeem(one, "command-3", "CHEAPER").await,
        Err(refused("discount_needs_a_purchase"))
    );
}

/// COS-006: guesses at the same moment do not pass the limit either.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn five_wrong_codes_an_hour() {
    let bazaar = Bazaar::open().await;
    let player = bazaar.player("Guesser").await;
    let other = bazaar.player("Patient").await;
    bazaar
        .code("REAL-ONE", "kind, amount", "'dark_matter', 100")
        .await;
    // What works does not count.
    for _ in 0..15 {
        bazaar
            .database
            .check_promotion_code(player, "REAL-ONE")
            .await
            .unwrap();
    }
    let guesses: Vec<String> = (0..20).map(|guess| format!("GUESS-{guess}")).collect();
    let results = futures_join(
        guesses
            .iter()
            .map(|guess| bazaar.database.check_promotion_code(player, guess)),
    )
    .await;
    let count = |code| {
        results
            .iter()
            .filter(|result| **result == Err(refused(code)))
            .count()
    };
    assert_eq!((count("code_unknown"), count("too_many_attempts")), (5, 15));
    // Not even the right one, nor in a purchase.
    assert_eq!(
        bazaar.redeem(player, "command-1", "REAL-ONE").await,
        Err(refused("too_many_attempts"))
    );
    assert_eq!(
        bazaar
            .buy(player, "command-1", "comet-avatar", 300, Some("REAL-ONE"))
            .await,
        Err(refused("too_many_attempts"))
    );
    bazaar.redeem(other, "command-1", "REAL-ONE").await.unwrap();
    bazaar
        .sql("UPDATE promotion_attempts SET attempted_at = attempted_at - INTERVAL '61 minutes'")
        .await;
    bazaar
        .redeem(player, "command-1", "REAL-ONE")
        .await
        .unwrap();
}

/// COS-005: fifty players, one use.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_single_use_code_works_once_for_fifty_players() {
    let bazaar = Bazaar::open().await;
    let players = bazaar.players(50).await;
    let pools = [
        bazaar.db.database(),
        bazaar.db.database(),
        bazaar.db.database(),
    ];
    bazaar
        .code(
            "ONLY-ONE",
            "kind, amount, max_uses",
            "'dark_matter', 700, 1",
        )
        .await;
    bazaar
        .code(
            "ONE-DISCOUNT",
            "kind, area, percent, max_uses",
            "'percent', 'shop', 50, 1",
        )
        .await;
    let results = futures_join(players.iter().enumerate().map(|(index, player)| {
        pools[index % 3].redeem_promotion_code(*player, "command-1", "ONLY-ONE")
    }))
    .await;
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| **result == Err(refused("code_used_up")))
            .count(),
        49,
        "{results:?}"
    );
    let results = futures_join(players.iter().enumerate().map(|(index, player)| {
        buy(
            &pools[index % 3],
            *player,
            "command-2",
            "comet-avatar",
            150,
            Some("ONE-DISCOUNT"),
        )
    }))
    .await;
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    let mut total = 0;
    for player in &players {
        total += balance(&bazaar.client, *player).await;
    }
    assert_eq!(total, 50 * START + 700 - 150);
}

/// COS-007.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn the_stock_of_a_sale_never_goes_below_zero() {
    let bazaar = Bazaar::open().await;
    let players = bazaar.players(20).await;
    let sale = bazaar.sale("cosmetic", "comet-avatar", 100, Some(5)).await;
    let results = futures_join(
        players
            .iter()
            .map(|player| bazaar.buy(*player, "command-1", "comet-avatar", 100, None)),
    )
    .await;
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 5);
    assert_eq!(
        results
            .iter()
            .filter(|result| **result == Err(refused("price_changed")))
            .count(),
        15,
        "{results:?}"
    );
    assert_eq!(
        bazaar
            .number(&format!(
                "SELECT COUNT(*) FROM shop_discount_uses WHERE sale_id = {sale}"
            ))
            .await,
        5
    );
    // Sold out: nobody sees it any more and the regular price is back.
    assert!(bazaar.database.current_sales().await.unwrap().is_empty());
    let late = players[results.iter().position(Result::is_err).unwrap()];
    bazaar
        .buy(late, "command-2", "comet-avatar", 300, None)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn limited_avatars_have_one_supply_for_purchases_and_awards() {
    let bazaar = Bazaar::open().await;
    let players = bazaar.players(20).await;
    bazaar
        .sql("UPDATE cosmetics SET stock_limit = 3 WHERE code = 'comet-avatar'")
        .await;
    bazaar
        .code("EDITION", "kind, reward_code", "'cosmetic', 'comet-avatar'")
        .await;
    let first = bazaar
        .redeem(players[0], "command-1", "EDITION")
        .await
        .unwrap();
    assert_eq!(
        bazaar
            .redeem(players[0], "command-1", "EDITION")
            .await
            .unwrap(),
        first
    );

    let results = futures_join(
        players[1..]
            .iter()
            .map(|player| bazaar.buy(*player, "command-2", "comet-avatar", 300, None)),
    )
    .await;
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        2,
        "{results:?}"
    );
    let mut late = None;
    for (&player, result) in players[1..].iter().zip(results) {
        if result.is_ok() {
            assert_eq!(
                bazaar
                    .buy(player, "command-2", "comet-avatar", 300, None)
                    .await,
                result
            );
            assert_eq!(balance(&bazaar.client, player).await, START - 300);
        } else {
            assert_eq!(result, Err(refused("cosmetic_sold_out")));
            assert_eq!(balance(&bazaar.client, player).await, START);
            late = Some(player);
        }
    }
    let late = late.unwrap();
    assert_eq!(
        bazaar.redeem(late, "command-3", "EDITION").await,
        Err(refused("cosmetic_sold_out"))
    );
    assert_eq!(
        bazaar
            .number("SELECT COUNT(*) FROM player_cosmetics WHERE cosmetic_code = 'comet-avatar'")
            .await,
        3
    );
    assert_eq!(
        bazaar
            .number("SELECT stock_used FROM cosmetics WHERE code = 'comet-avatar'")
            .await,
        3
    );
    // Administrative restock adds one copy. A rejected redemption consumed no use.
    bazaar
        .sql("UPDATE cosmetics SET stock_limit = 4 WHERE code = 'comet-avatar'")
        .await;
    bazaar.redeem(late, "command-3", "EDITION").await.unwrap();
    assert_eq!(
        bazaar
            .number("SELECT stock_used FROM cosmetics WHERE code = 'comet-avatar'")
            .await,
        4
    );
}

/// COS-007: the server's time decides, and what the page showed before is not
/// a price any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sale_price_counts_only_in_its_window() {
    let bazaar = Bazaar::open().await;
    let player = bazaar.player("Buyer").await;
    bazaar
        .sql(&format!(
            "INSERT INTO matrix_progress(user_id,source,points) VALUES ({player},'earlier',120)"
        ))
        .await;
    bazaar.give(player, 20_000).await;
    bazaar.sale("item", "booster-research", 600, None).await;
    bazaar.sale("cosmetic", "matrix-badge", 200, None).await;
    let window = |from: i32, to: i32| {
        format!(
            "UPDATE shop_sales SET starts_at = clock_timestamp() + INTERVAL '{from} minutes',
                                   ends_at = clock_timestamp() + INTERVAL '{to} minutes'"
        )
    };
    let price = || async {
        let shop = bazaar.database.premium_shop(player).await.unwrap();
        let shown = |code: &str| {
            shop.items
                .iter()
                .find(|item| item.code == code)
                .unwrap()
                .price
        };
        let badge = bazaar.database.cosmetic_shop(player).await.unwrap();
        let badge = badge
            .iter()
            .find(|offer| offer.cosmetic.code == "matrix-badge")
            .unwrap()
            .cosmetic
            .price
            .unwrap();
        (shown("booster-research"), badge)
    };
    let changed = Err(refused("price_changed"));
    for (from, to) in [(1, 60), (-60, -1)] {
        bazaar.sql(&window(from, to)).await;
        assert_eq!(price().await, (1_000, 500));
        assert_eq!(
            bazaar
                .database
                .buy_premium_item(player, &item("command-1", "booster-research", 600))
                .await,
            changed
        );
        assert_eq!(
            bazaar
                .buy(player, "command-1", "matrix-badge", 200, None)
                .await,
            changed
        );
    }
    bazaar.sql(&window(-1, 60)).await;
    assert_eq!(price().await, (600, 200));
    // Also the old higher price: nobody pays more than what is asked now.
    assert_eq!(
        bazaar
            .database
            .buy_premium_item(player, &item("command-1", "booster-research", 1_000))
            .await,
        changed
    );
    let before = balance(&bazaar.client, player).await;
    let bought = bazaar
        .database
        .buy_premium_item(player, &item("command-1", "booster-research", 600))
        .await
        .unwrap();
    assert_eq!(bought["paid"], 600);
    bazaar
        .buy(player, "command-2", "matrix-badge", 200, None)
        .await
        .unwrap();
    assert_eq!(balance(&bazaar.client, player).await, before - 800);
}

/// COS-008, and nothing is free by accident.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_code_and_a_sale_do_not_add_up() {
    let bazaar = Bazaar::open().await;
    let player = bazaar.player("Buyer").await;
    bazaar.give(player, 20_000).await;
    bazaar
        .sql(&format!(
            "INSERT INTO matrix_progress (user_id, source, points) VALUES ({player}, 'earlier', 120)"
        ))
        .await;
    bazaar.sale("cosmetic", "matrix-cruiser", 900, None).await;
    for (code, percent) in [("SMALL", 10), ("LARGE", 50)] {
        bazaar
            .code(
                code,
                "kind, area, percent",
                &format!("'percent', 'shop', {percent}"),
            )
            .await;
    }
    bazaar
        .code("HUGE", "kind, area, amount", "'fixed', 'shop', 5000")
        .await;
    bazaar
        .code(
            "FREE-FOR-YOU",
            "kind, area, amount, allow_free",
            "'fixed', 'shop', 5000, TRUE",
        )
        .await;
    bazaar
        .code(
            "ONLY-BADGE",
            "kind, area, percent, items",
            "'percent', 'shop', 50, '{matrix-badge}'",
        )
        .await;
    bazaar
        .code(
            "FOR-MONEY",
            "kind, area, percent",
            "'percent', 'payment', 50",
        )
        .await;

    let checked = bazaar
        .database
        .check_promotion_code(player, "SMALL")
        .await
        .unwrap();
    let prices = checked["prices"].as_array().unwrap();
    let of = |code: &str| {
        let found = prices.iter().find(|price| price["code"] == code).unwrap();
        (found["price"].as_i64().unwrap(), found["by"].clone())
    };
    assert_eq!(of("matrix-cruiser"), (900, json!("sale")));
    assert_eq!(of("matrix-badge"), (450, json!("code")));
    assert!(prices.iter().all(|price| price["type"] != "pack"));

    for (code, reason) in [
        ("HUGE", "code_not_applicable"),
        ("ONLY-BADGE", "code_not_applicable"),
        ("FOR-MONEY", "code_not_applicable"),
        // 10% off the sale price would be 810.
        ("SMALL", "price_changed"),
    ] {
        assert_eq!(
            bazaar
                .buy(player, "command-1", "matrix-cruiser", 810, Some(code))
                .await,
            Err(refused(reason)),
            "{code}"
        );
    }
    // The sale is lower, so the code is kept for another time.
    bazaar
        .buy(player, "command-1", "matrix-cruiser", 900, Some("SMALL"))
        .await
        .unwrap();
    let used = "SELECT COUNT(*) FROM shop_discount_uses WHERE code_id IS NOT NULL";
    assert_eq!(bazaar.number(used).await, 0);
    let before = balance(&bazaar.client, player).await;
    // 50% of 500, also on a booster.
    bazaar
        .buy(player, "command-2", "matrix-badge", 250, Some("LARGE"))
        .await
        .unwrap();
    let free = bazaar
        .database
        .buy_premium_item_with_code(
            player,
            &item("command-3", "booster-research", 0),
            Some("FREE-FOR-YOU"),
        )
        .await
        .unwrap();
    assert_eq!(free["paid"], 0);
    assert_eq!(balance(&bazaar.client, player).await, before - 250);
    assert_eq!(bazaar.number(used).await, 2);
    // Without the code it has its price.
    assert_eq!(
        bazaar
            .database
            .buy_premium_item(player, &item("command-4", "booster-building", 0))
            .await,
        Err(refused("price_changed"))
    );
    // The database refuses what staff cannot mean.
    for values in ["'percent', 'shop', 100", "'percent', 'payment', 100"] {
        let result = bazaar
            .client
            .batch_execute(&format!(
                "INSERT INTO promotion_codes (code, starts_at, ends_at, kind, area, percent)
                 VALUES ('EVERYTHING', now(), now() + INTERVAL '1 day', {values})"
            ))
            .await;
        assert!(result.is_err(), "{values}");
    }
}

/// A gift that comes back returns what it cost, not what it is worth.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declined_gift_returns_the_lowered_price() {
    let bazaar = Bazaar::open().await;
    let (sender, friend) = (bazaar.player("Sender").await, bazaar.player("Friend").await);
    bazaar
        .code("HALF", "kind, area, percent", "'percent', 'shop', 50")
        .await;
    let gift = PremiumPurchaseInput {
        gift_to: Some("Friend".to_string()),
        ..item("command-1", "booster-research", 500)
    };
    let sent = bazaar
        .database
        .buy_premium_item_with_code(sender, &gift, Some("HALF"))
        .await
        .unwrap();
    assert_eq!(balance(&bazaar.client, sender).await, START - 500);
    assert_eq!(bazaar.points(sender).await, 5);
    bazaar
        .database
        .answer_premium_gift(friend, sent["giftId"].as_i64().unwrap(), false)
        .await
        .unwrap();
    assert_eq!(balance(&bazaar.client, sender).await, START);
    assert_eq!(bazaar.points(sender).await, 0);
    // The code was for nothing, so it is good again.
    bazaar
        .database
        .check_promotion_code(sender, "HALF")
        .await
        .unwrap();
}

/// COS-001 to COS-003.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cosmetics_are_owned_once_and_seen_by_others() {
    let bazaar = Bazaar::open().await;
    let (owner, viewer) = (bazaar.player("Owner").await, bazaar.player("Viewer").await);
    bazaar.give(owner, 20_000).await;
    let (first, second) = tokio::join!(
        bazaar.buy(owner, "command-1", "neon-fleet-trail", 800, None),
        bazaar.buy(owner, "command-2", "neon-fleet-trail", 800, None)
    );
    assert!(first.is_ok() != second.is_ok());
    assert_eq!(
        first.and(second),
        Err(refused("already_owned")),
        "one of the two"
    );
    assert_eq!(
        balance(&bazaar.client, owner).await,
        START + 20_000 - 800,
        "paid once"
    );
    assert_eq!(
        bazaar
            .buy(owner, "blocked-sentinel", "matrix-cruiser", 1_500, None)
            .await,
        Err(refused("matrix_level_too_low"))
    );
    bazaar
        .sql(&format!(
            "INSERT INTO matrix_progress (user_id, source, points) VALUES ({owner}, 'earlier', 120)"
        ))
        .await;
    bazaar
        .buy(owner, "command-3", "matrix-cruiser", 1_500, None)
        .await
        .unwrap();
    bazaar
        .buy(owner, "command-4", "matrix-badge", 500, None)
        .await
        .unwrap();
    assert!(bazaar.seen(viewer, owner).await.is_empty(), "not worn yet");
    assert_eq!(
        bazaar.database.wear_cosmetic(owner, "solar-foundry").await,
        Err(PremiumShopError::NotFound("cosmetic")),
        "not owned"
    );
    for code in ["neon-fleet-trail", "matrix-badge", "matrix-cruiser"] {
        bazaar.database.wear_cosmetic(owner, code).await.unwrap();
    }
    // One of a kind.
    assert_eq!(
        bazaar.seen(viewer, owner).await,
        ["matrix-badge", "matrix-cruiser"]
    );
    // Two clicks at once leave one.
    let (one, other) = tokio::join!(
        bazaar.database.wear_cosmetic(owner, "neon-fleet-trail"),
        bazaar.database.wear_cosmetic(owner, "matrix-cruiser")
    );
    assert!(one.is_ok() && other.is_ok(), "{one:?} {other:?}");
    assert_eq!(bazaar.seen(viewer, owner).await.len(), 2);
    bazaar
        .database
        .take_off_cosmetic(owner, "ship_skin")
        .await
        .unwrap();
    assert_eq!(bazaar.seen(viewer, owner).await, ["matrix-badge"]);
    // Off the shelf, but the owner keeps it.
    bazaar.sql("UPDATE cosmetics SET active = FALSE").await;
    assert_eq!(bazaar.seen(viewer, owner).await, ["matrix-badge"]);
    assert_eq!(
        bazaar
            .buy(viewer, "command-1", "matrix-badge", 500, None)
            .await,
        Err(PremiumShopError::NotFound("cosmetic"))
    );
    // Not across universes.
    let elsewhere = universe(&bazaar.database, "Elsewhere").await;
    bazaar
        .sql(&format!(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Far', 'far@example.test', 'x', {elsewhere})"
        ))
        .await;
    let far = bazaar
        .number("SELECT id::BIGINT FROM users WHERE username = 'Far'")
        .await as i32;
    assert!(bazaar.seen(far, owner).await.is_empty());
    // What is not sold has no price to offer.
    bazaar.sql("UPDATE cosmetics SET active = TRUE").await;
    assert_eq!(
        bazaar
            .buy(owner, "command-9", "architect-theme", 1, None)
            .await,
        Err(PremiumShopError::NotFound("cosmetic"))
    );
    assert_eq!(
        bazaar
            .buy(viewer, "command-9", "matrix-battleship", 2_500, None)
            .await,
        Err(refused("matrix_level_too_low"))
    );
}

#[tokio::test]
async fn matrix_shop_badges_follow_entitlements_and_keep_independent_awards() {
    let bazaar = Bazaar::open().await;
    let buyer = bazaar.player("Buyer").await;
    let other = bazaar.player("Other").await;
    bazaar.give(buyer, 40_000).await;
    let catalogue = bazaar.database.cosmetic_shop(buyer).await.unwrap();
    let items = [
        ("cargo-cult-badge", 1, 250),
        ("moon-cheese-badge", 2, 400),
        ("matrix-badge", 3, 500),
        ("space-pirate-badge", 4, 900),
        ("galaxy-brain-badge", 6, 1800),
        ("im-rich-badge", 10, 25000),
    ];
    for (code, level, price) in items {
        let offer = catalogue
            .iter()
            .find(|row| row.cosmetic.code == code)
            .unwrap();
        assert_eq!(offer.cosmetic.kind, "badge");
        assert_eq!(offer.cosmetic.style, code);
        assert_eq!(offer.cosmetic.matrix_level, Some(level));
        assert_eq!(offer.cosmetic.price, Some(price));
        assert!(!offer.unlocked);
        assert_eq!(
            bazaar.buy(buyer, code, code, price, None).await,
            Err(refused("matrix_level_too_low"))
        );
    }
    bazaar
        .sql(&format!(
            "INSERT INTO matrix_progress(user_id,source,points) VALUES ({buyer},'earlier',2500);
         INSERT INTO user_badges(user_id,badge_id,display_slot)
         SELECT {buyer},id,1 FROM badges WHERE code='cargo-cult-badge'"
        ))
        .await;
    for (code, _, price) in items {
        let receipt = bazaar.buy(buyer, code, code, price, None).await.unwrap();
        assert_eq!(
            bazaar.buy(buyer, code, code, price, None).await.unwrap(),
            receipt
        );
    }
    let badges = bazaar.database.badges_of(Some(buyer)).await.unwrap();
    let gifts = bazaar.database.gifts_for(other).await.unwrap();
    for (code, _, _) in items {
        let badge = badges.iter().find(|item| item.code == code).unwrap();
        assert!(badge.earned_at_unix.is_some() && badge.public);
        assert!(!gifts.badges.iter().any(|entry| entry.id == badge.id));
        assert_eq!(
            bazaar.database.grant_badge(other, badge.id).await.unwrap(),
            None
        );
    }
    // Staff, promotion and season grants all insert the entitlement directly.
    bazaar
        .code(
            "PIRATE",
            "kind, reward_code",
            "'cosmetic', 'space-pirate-badge'",
        )
        .await;
    bazaar.redeem(other, "pirate-code", "PIRATE").await.unwrap();
    let visible = |player: i32, code: &str| {
        format!(
        "SELECT COUNT(*) FROM shown_player_badges({player}) u JOIN badges b ON b.id=u.badge_id WHERE b.code='{code}'"
    )
    };
    assert_eq!(
        bazaar.number(&visible(other, "space-pirate-badge")).await,
        1
    );
    bazaar.sql(&format!(
        "DELETE FROM player_cosmetics WHERE user_id={buyer} AND cosmetic_code='cargo-cult-badge';
         UPDATE player_cosmetics SET user_id={other} WHERE user_id={buyer} AND cosmetic_code='im-rich-badge'"
    )).await;
    assert_eq!(bazaar.number(&visible(buyer, "cargo-cult-badge")).await, 1);
    assert_eq!(bazaar.number(&visible(buyer, "im-rich-badge")).await, 0);
    assert_eq!(bazaar.number(&visible(other, "im-rich-badge")).await, 1);
    bazaar
        .sql("UPDATE cosmetics SET matrix_level=7 WHERE code='matrix-badge'")
        .await;
    bazaar
        .sql(include_str!(
            "../../../database/sql/steps/398_matrix_shop_badges.sql"
        ))
        .await;
    assert_eq!(
        bazaar
            .number("SELECT matrix_level::BIGINT FROM cosmetics WHERE code='matrix-badge'")
            .await,
        7
    );
    assert_eq!(bazaar.number(&format!("SELECT COUNT(*) FROM user_badges WHERE user_id={buyer} AND display_slot=1 AND NOT from_cosmetic")).await,1);
}

#[tokio::test]
async fn matrix_portraits_are_purchased_once_and_persist_when_switched_or_delisted() {
    let bazaar = Bazaar::open().await;
    let (owner, viewer) = (bazaar.player("Owner").await, bazaar.player("Viewer").await);
    bazaar.give(owner, 20_000).await;
    let portraits = [
        ("redditor", 300),
        ("doomer", 300),
        ("veteran", 500),
        ("starfan", 500),
        ("matrixfan", 500),
        ("fortress", 800),
        ("fedora", 300),
        ("troll", 500),
        ("memester", 300),
        ("catpilot", 800),
        ("voidwhale", 1200),
        ("solaris", 1200),
        ("archivist", 800),
        ("spore", 800),
        ("eclipse", 1200),
    ];
    let shop = bazaar.database.cosmetic_shop(owner).await.unwrap();
    let mut shelf = shop.iter().filter(|item| item.cosmetic.kind == "avatar");
    assert_eq!(shelf.next().unwrap().cosmetic.code, "comet-avatar");
    let mut expected = balance(&bazaar.client, owner).await;
    for (name, price) in portraits {
        let code = format!("{name}-avatar");
        let offer = shelf.next().unwrap();
        assert_eq!(offer.cosmetic.code, code);
        assert!(offer.unlocked && !offer.owned);
        assert_eq!(offer.cosmetic.style, code);
        assert_eq!(offer.cosmetic.price, Some(price));
        assert_eq!(
            bazaar.database.wear_cosmetic(viewer, &code).await,
            Err(PremiumShopError::NotFound("cosmetic"))
        );
        let command = format!("purchase-{code}");
        let receipt = bazaar
            .buy(owner, &command, &code, price, None)
            .await
            .unwrap();
        assert_eq!(
            bazaar
                .buy(owner, &command, &code, price, None)
                .await
                .unwrap(),
            receipt
        );
        expected -= i64::from(price);
        assert_eq!(balance(&bazaar.client, owner).await, expected);
        bazaar.database.wear_cosmetic(owner, &code).await.unwrap();
        assert_eq!(bazaar.seen(viewer, owner).await, [code]);
    }
    let rest: Vec<_> = shelf.collect();
    let remaining: Vec<String> = bazaar
        .client
        .query(
            "SELECT code FROM cosmetics WHERE kind = 'avatar' AND price IS NOT NULL
             AND active AND position >= 85 AND portrait_available(code) ORDER BY position, code",
            &[],
        )
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        rest.iter()
            .map(|item| item.cosmetic.code.as_str())
            .collect::<Vec<_>>(),
        remaining
    );
    for (code, level) in [
        ("commander-avatar", 4),
        ("uwu-avatar", 2),
        ("lonely-avatar", 3),
    ] {
        let offer = rest.iter().find(|row| row.cosmetic.code == code).unwrap();
        assert_eq!(offer.cosmetic.matrix_level, Some(level));
        assert!(!offer.unlocked);
        let price = offer.cosmetic.price.unwrap();
        assert_eq!(
            bazaar.buy(viewer, code, code, price, None).await,
            Err(refused("matrix_level_too_low"))
        );
    }
    assert_eq!(
        bazaar
            .buy(owner, "duplicate", "eclipse-avatar", 1200, None)
            .await,
        Err(refused("already_owned"))
    );
    assert_eq!(balance(&bazaar.client, owner).await, expected);
    bazaar
        .sql("UPDATE cosmetics SET active=FALSE WHERE code='eclipse-avatar'")
        .await;
    bazaar
        .sql(include_str!(
            "../../../database/sql/steps/360_matrix_avatars.sql"
        ))
        .await;
    let reopened = bazaar.db.database();
    let owned = reopened.owned_cosmetics(owner).await.unwrap();
    assert_eq!(owned.len(), portraits.len());
    let worn = owned.iter().filter(|item| item.worn).collect::<Vec<_>>();
    assert_eq!(worn.len(), 1);
    assert_eq!(worn[0].cosmetic.code, "eclipse-avatar");
    assert!(!worn[0].cosmetic.active);
    reopened.take_off_cosmetic(owner, "avatar").await.unwrap();
    assert!(bazaar.seen(viewer, owner).await.is_empty());
    assert_eq!(bazaar.owns(owner).await.len(), portraits.len());
}

/// GEN-011, COS-001: everything worn, nothing gained.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cosmetics_change_nothing_in_the_game() {
    let bazaar = Bazaar::open().await;
    let player = bazaar.player("Dandy").await;
    bazaar
        .sql(
            "UPDATE planets SET metal_mine = 10, solar_plant = 20, crystal_mine = 8,
                                rocket_launcher = 50, light_fighter = 20",
        )
        .await;
    let planet = bazaar
        .number("SELECT id::BIGINT FROM planets")
        .await
        .to_string();
    let state = || async {
        let production = bazaar
            .database
            .gameplay_resource_projection_for_user(&player.to_string(), &planet)
            .await
            .unwrap()
            .unwrap();
        let score = bazaar
            .database
            .gameplay_score_for_user(&player.to_string())
            .await
            .unwrap();
        let bonuses = premium_bonuses(&bazaar.client, player).await.unwrap();
        assert_eq!(bonuses, PremiumBonuses::default());
        (
            production.metal_per_hour,
            production.crystal_per_hour,
            production.deuterium_per_hour,
            format!("{score:?}"),
            bazaar
                .number("SELECT COUNT(*) FROM gameplay_modifiers")
                .await,
            bazaar.number("SELECT COUNT(*) FROM premium_effects").await,
        )
    };
    let before = state().await;
    bazaar
        .sql(&format!(
            "INSERT INTO player_cosmetics (user_id, cosmetic_code, kind, source, worn)
             SELECT {player}, code, kind, 'promotion',
                    row_number() OVER (PARTITION BY kind ORDER BY code) = 1 FROM cosmetics"
        ))
        .await;
    assert_eq!(bazaar.seen(player, player).await.len(), 9);
    assert_eq!(state().await, before);
    // A cosmetic has no column that could hold an effect.
    let columns: Vec<String> = bazaar
        .client
        .query(
            "SELECT column_name::TEXT FROM information_schema.columns
             WHERE table_name = 'cosmetics' ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        columns,
        [
            "active",
            "code",
            "description",
            "kind",
            "matrix_level",
            "name",
            "position",
            "price",
            "rarity",
            "stock_limit",
            "stock_used",
            "style",
            "target",
            "updated_at"
        ]
    );
}

/// COS-009, COS-010.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_matrix_pays_each_level_once() {
    let bazaar = Bazaar::open().await;
    let player = bazaar.player("Neo").await;
    let first = bazaar.database.matrix_progress(player).await.unwrap();
    assert_eq!((first.points, first.level), (0, 0));
    assert_eq!(
        bazaar.database.claim_matrix_level(player, 1).await,
        Err(refused("level_not_reached"))
    );
    // Ten calls on one day are one visit.
    let visits = futures_join((0..10).map(|_| bazaar.database.visit_matrix(player))).await;
    assert!(visits.iter().all(Result::is_ok), "{visits:?}");
    assert_eq!(bazaar.points(player).await, 10);
    let today = bazaar.database.matrix_progress(player).await.unwrap();
    assert!(today.visited_today);
    assert_eq!((today.level, today.next_level_at), (1, Some(50)));
    bazaar
        .sql("UPDATE matrix_progress SET last_day = last_day - 1")
        .await;
    bazaar.database.visit_matrix(player).await.unwrap();
    assert_eq!(bazaar.points(player).await, 20);

    // By the highest score, and never twice for the same.
    for (score, points) in [
        (1_999, 25),
        (20_500, 120),
        (3_000, 120),
        (20_999, 120),
        (21_000, 125),
    ] {
        bazaar
            .client
            .execute(
                "INSERT INTO player_scores (user_id, total_score) VALUES ($1, $2::BIGINT)
                 ON CONFLICT (user_id) DO UPDATE SET total_score = EXCLUDED.total_score",
                &[&player, &i64::from(score)],
            )
            .await
            .unwrap();
        bazaar.database.visit_matrix(player).await.unwrap();
        assert_eq!(bazaar.points(player).await, points, "score {score}");
    }
    for level in [1, 3] {
        let claims =
            futures_join((0..20).map(|_| bazaar.database.claim_matrix_level(player, level))).await;
        assert!(claims.iter().all(|claim| *claim == claims[0]), "{claims:?}");
        claims[0].as_ref().unwrap();
    }
    assert_eq!(bazaar.owns(player).await, ["signal-badge"]);
    // 48 hours of the booster, once.
    assert_eq!(
        bazaar
            .number(
                "SELECT SUM(EXTRACT(EPOCH FROM ends_at - starts_at))::BIGINT FROM premium_effects"
            )
            .await,
        48 * 3_600
    );
    assert_eq!(
        bazaar.database.claim_matrix_level(player, 4).await,
        Err(refused("level_not_reached"))
    );
    assert_eq!(
        bazaar.database.claim_matrix_level(player, 11).await,
        Err(PremiumShopError::NotFound("level"))
    );
    assert_eq!(
        bazaar
            .database
            .matrix_progress(player)
            .await
            .unwrap()
            .claimed,
        [1, 3]
    );
}

/// IDN-005.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unverified_account_neither_redeems_nor_buys() {
    let bazaar = Bazaar::open().await;
    let player = bazaar.player("Unknown").await;
    bazaar
        .code("GIFT", "kind, amount", "'dark_matter', 100")
        .await;
    bazaar.database.visit_matrix(player).await.unwrap();
    bazaar.sql("UPDATE users SET email_verified = FALSE").await;
    let unverified = Err(PremiumShopError::EmailUnverified);
    for code in ["GIFT", "NOT-A-CODE"] {
        assert_eq!(bazaar.redeem(player, "command-1", code).await, unverified);
        assert_eq!(
            bazaar.database.check_promotion_code(player, code).await,
            unverified
        );
    }
    assert_eq!(
        bazaar
            .buy(player, "command-1", "comet-avatar", 300, None)
            .await,
        unverified
    );
    assert_eq!(
        bazaar.database.claim_matrix_level(player, 1).await,
        unverified
    );
    assert_eq!(balance(&bazaar.client, player).await, START);
    assert!(bazaar.owns(player).await.is_empty());
}

// ---------------------------------------------------------------------------
// Dark Matter for money
// ---------------------------------------------------------------------------

async fn money_order(
    shop: &Shop,
    user_id: i32,
    command: &str,
    code: Option<&str>,
    shown_minor: Option<i64>,
) -> Result<PaymentCheckout, PurchaseError> {
    shop.database
        .create_discounted_payment_order(
            &shop.gateways,
            SITE,
            "shard-test",
            user_id,
            &order_input(shop.bank.provider(), command, "dm-500"),
            &PaymentOrderDiscount {
                promo_code: code.map(str::to_string),
                shown_minor,
                shown_terms_version: None,
            },
        )
        .await
}

fn reason(result: Result<PaymentCheckout, PurchaseError>) -> &'static str {
    match result {
        Err(PurchaseError::Refused(code)) => code,
        other => panic!("{other:?}"),
    }
}

const USES: &str = "SELECT COUNT(*) FROM shop_discount_uses WHERE state = ";

/// An order holds its code until it is given up, and a refund returns what was
/// paid with the code, not the regular price.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_code_on_a_payment() {
    let shop = Shop::open(Provider::Stripe).await;
    let (other, _) = sign_up(&shop.database, &shop.client, "Other").await;
    shop.client
        .batch_execute(
            "INSERT INTO promotion_codes
                 (code, starts_at, ends_at, kind, area, percent, amount, currency, max_uses)
             VALUES ('ONE-ORDER', now(), now() + INTERVAL '1 day', 'percent', 'payment', 33,
                     NULL, NULL, 1),
                    ('ALL-OF-IT', now(), now() + INTERVAL '1 day', 'fixed', 'payment', NULL,
                     299, 'USD', NULL)",
        )
        .await
        .unwrap();
    // A payment is never free.
    assert_eq!(
        reason(money_order(&shop, other, "command-0", Some("ALL-OF-IT"), None).await),
        "code_not_applicable"
    );
    assert_eq!(
        reason(money_order(&shop, other, "command-0", Some("ONE-ORDER"), Some(299)).await),
        "price_changed"
    );
    // Two at once: one gets the code. 33% of 2.99 is 0.98.
    let (one, two) = tokio::join!(
        money_order(
            &shop,
            shop.user_id,
            "command-1",
            Some("ONE-ORDER"),
            Some(201)
        ),
        money_order(&shop, other, "command-1", Some("ONE-ORDER"), Some(201))
    );
    let (order, buyer, loser) = match (one, two) {
        (Ok(order), Err(PurchaseError::Refused("code_used_up"))) => {
            (order.order, shop.user_id, other)
        }
        (Err(PurchaseError::Refused("code_used_up")), Ok(order)) => {
            (order.order, other, shop.user_id)
        }
        both => panic!("{both:?}"),
    };
    assert_eq!((order.amount_minor, order.dark_matter), (201, 500));
    assert_eq!(shop.number(&format!("{USES} 'reserved'")).await, 1);
    // Given up, so that the other can have it.
    shop.database
        .cancel_payment_order(&shop.gateways, buyer, order.id)
        .await
        .unwrap();
    assert_eq!(shop.number(&format!("{USES} 'released'")).await, 1);
    let taken = money_order(&shop, loser, "command-2", Some("ONE-ORDER"), None)
        .await
        .unwrap()
        .order;
    // A payment that failed long ago does not hold it for ever.
    shop.client
        .execute(
            "UPDATE payment_orders SET status = 'failed',
                    checkout_started_at = now() - INTERVAL '3 hours' WHERE id = $1",
            &[&taken.id],
        )
        .await
        .unwrap();
    let last = money_order(&shop, shop.user_id, "command-3", Some("ONE-ORDER"), None)
        .await
        .unwrap()
        .order;

    let stored = shop.stored(last.id).await;
    let start = shop.balance().await;
    shop.deliver(&shop.bank.pay(&stored, stored.amount))
        .await
        .unwrap();
    assert_eq!(shop.balance().await, start + 500);
    assert_eq!(shop.number(&format!("{USES} 'used'")).await, 1);
    let refundable =
        shop.database.payment_order_detail(last.id).await.unwrap().1["refundable"].clone();
    assert_eq!(refundable, 201, "what was paid");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sale_on_a_payment() {
    let shop = Shop::open(Provider::Stripe).await;
    shop.client
        .batch_execute(
            "INSERT INTO shop_sales
                 (target_kind, target_code, currency, price, starts_at, ends_at, stock)
             VALUES ('pack', 'dm-500', 'USD', 150, now(), now() + INTERVAL '1 day', 1)",
        )
        .await
        .unwrap();
    let price = || async {
        shop.database
            .payment_offer(&shop.gateways)
            .await
            .unwrap()
            .packs[0]
            .prices[0]
            .1
    };
    assert_eq!(price().await, 150);
    let order = money_order(&shop, shop.user_id, "command-1", None, Some(150))
        .await
        .unwrap()
        .order;
    assert_eq!(order.amount_minor, 150);
    assert_eq!(price().await, 299, "the only piece is held");
    assert_eq!(
        reason(money_order(&shop, shop.user_id, "command-2", None, Some(150)).await),
        "price_changed"
    );
    // The page shown before the sale: the same.
    shop.client
        .batch_execute("UPDATE shop_sales SET stock = NULL")
        .await
        .unwrap();
    assert_eq!(
        reason(money_order(&shop, shop.user_id, "command-2", None, Some(299)).await),
        "price_changed"
    );
    let sales = shop.database.current_sales().await.unwrap();
    assert_eq!(sales[0].target, SaleTarget::Pack);
    // The command again leads to the same order, whatever the price is now.
    shop.client
        .batch_execute("UPDATE shop_sales SET ends_at = now()")
        .await
        .unwrap();
    let again = money_order(&shop, shop.user_id, "command-1", None, Some(150))
        .await
        .unwrap();
    assert_eq!(again.order.id, order.id);
}

// ---------------------------------------------------------------------------
// Universes and older databases
// ---------------------------------------------------------------------------

async fn set_state(database: &Database, id: i64, next: UniverseState) {
    let notice = LocalizedText::new();
    database
        .change_universe(id, UniverseChange::State { next, notice }, ADMIN)
        .await
        .expect("change state");
}

async fn universe(database: &Database, name: &str) -> i64 {
    let input = UniverseCreateInput {
        name: name.to_string(),
        speed: 1,
        registration_open: true,
        seed: Some(42),
    };
    let id = database
        .create_universe(input, ADMIN)
        .await
        .expect("create universe")
        .id;
    set_state(database, id, UniverseState::Online).await;
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_of_universes_keeps_what_players_own() {
    let bazaar = Bazaar::open().await;
    let (source, target) = (
        universe(&bazaar.database, "Source").await,
        universe(&bazaar.database, "Target").await,
    );
    bazaar
        .sql(&format!(
            "INSERT INTO users (username, email, password_hash, universe_id, email_verified)
             VALUES ('Mover', 'mover@example.test', 'x', {source}, TRUE),
                    ('Local', 'local@example.test', 'x', {target}, TRUE)"
        ))
        .await;
    let id = |name: &str| format!("SELECT id::BIGINT FROM users WHERE username = '{name}'");
    let mover = bazaar.number(&id("Mover")).await as i32;
    let local = bazaar.number(&id("Local")).await as i32;
    bazaar.give(mover, 5_000).await;
    bazaar
        .sql(&format!(
            "INSERT INTO matrix_progress(user_id,source,points) VALUES ({mover},'earlier',120)"
        ))
        .await;
    bazaar
        .code(
            "ONCE",
            "kind, area, percent, max_uses",
            "'percent', 'shop', 50, 1",
        )
        .await;
    bazaar
        .buy(mover, "command-1", "matrix-badge", 250, Some("ONCE"))
        .await
        .unwrap();
    bazaar
        .database
        .wear_cosmetic(mover, "matrix-badge")
        .await
        .unwrap();
    bazaar.database.visit_matrix(mover).await.unwrap();
    bazaar.database.claim_matrix_level(mover, 1).await.unwrap();
    let points = bazaar.points(mover).await;
    assert!(bazaar.seen(local, mover).await.is_empty());

    for id in [source, target] {
        set_state(&bazaar.database, id, UniverseState::Maintenance).await;
    }
    let plan = bazaar
        .database
        .plan_universe_merge(source, target)
        .await
        .unwrap();
    bazaar
        .database
        .start_universe_merge(source, target, &plan.digest, ADMIN)
        .await
        .unwrap();
    let mut done = false;
    for _ in 0..500 {
        bazaar.database.advance_universe_merge().await.unwrap();
        let progress = bazaar.database.universe_merge_progress(source).await;
        done = progress.unwrap().unwrap().phase == UniverseMergePhase::Done;
        if done {
            break;
        }
    }
    assert!(done);
    assert_eq!(bazaar.owns(mover).await, ["matrix-badge", "signal-badge"]);
    assert_eq!(bazaar.seen(local, mover).await, ["matrix-badge"]);
    assert_eq!(bazaar.points(mover).await, points);
    assert_eq!(
        bazaar
            .database
            .matrix_progress(mover)
            .await
            .unwrap()
            .claimed,
        [1]
    );
    assert_eq!(
        bazaar.database.check_promotion_code(local, "ONCE").await,
        Err(refused("code_used_up"))
    );
}

/// A database that has the tables of step 10 with something in them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cosmetics_from_the_old_tables_are_carried_over() {
    let bazaar = Bazaar::open().await;
    let player = bazaar.player("Old").await;
    bazaar
        .sql(&format!(
            "DROP TABLE shop_discount_uses, promotion_attempts, promotion_settings, shop_sales,
                        promotion_codes, matrix_claims, matrix_progress, matrix_levels,
                        matrix_sources, player_cosmetics, cosmetics CASCADE;
             INSERT INTO user_cosmetics (user_id, cosmetic_item_id)
             SELECT {player}, id FROM shop_cosmetic_items
             WHERE item_code IN ('matrix_badge', 'matrix_battleship');
             INSERT INTO matrix_theme_progress (user_id, matrix_points) VALUES ({player}, 60);"
        ))
        .await;
    // Replay the real legacy conversion SQL without punching holes in the
    // migration ledger of a current database. Production rejects gaps.
    for sql in [
        include_str!("../../../database/sql/steps/180_cosmetics.sql"),
        include_str!("../../../database/sql/steps/181_promotions_and_sales.sql"),
        include_str!("../../../database/sql/steps/182_matrix_track.sql"),
        include_str!("../../../database/sql/steps/240_shop_prices_and_refunds.sql"),
        include_str!("../../../database/sql/steps/397_avatar_stock.sql"),
        include_str!("../../../database/sql/steps/398_matrix_shop_badges.sql"),
        include_str!("../../../database/sql/steps/399_combat_styles.sql"),
    ] {
        bazaar.sql(sql).await;
    }
    assert_eq!(
        bazaar.owns(player).await,
        ["matrix-badge", "matrix-battleship"]
    );
    let progress = bazaar.database.matrix_progress(player).await.unwrap();
    assert_eq!((progress.points, progress.level), (60, 2));
    assert_eq!(
        bazaar
            .number(&format!(
        "SELECT COUNT(*) FROM shown_player_badges({player}) u JOIN badges b ON b.id=u.badge_id
         WHERE b.code='matrix-badge'"
    ))
            .await,
        1
    );
}

#[tokio::test]
async fn holiday_portraits_follow_short_annual_utc_windows() {
    let bazaar = Bazaar::open().await;
    assert_eq!(
        bazaar
            .number(
                "SELECT count(*) FROM (VALUES
         ('2026-12-23 23:59:59+00',false,false),
         ('2026-12-24 00:00:00+00',true,false),
         ('2026-12-26 23:59:59+00',true,false),
         ('2026-12-27 00:00:00+00',false,false),
         ('2026-12-30 23:59:59+00',false,false),
         ('2026-12-31 00:00:00+00',false,true),
         ('2027-01-02 23:59:59+00',false,true),
         ('2027-01-03 00:00:00+00',false,false),
         ('2027-12-25 01:00:00+02',true,false)
         ) AS moments(moment,santa,newyear)
         WHERE portrait_available('santa-avatar',moment::timestamptz) IS DISTINCT FROM santa
            OR portrait_available('newyear-avatar',moment::timestamptz) IS DISTINCT FROM newyear"
            )
            .await,
        0
    );
    let player = bazaar.player("Visitor").await;
    bazaar.give(player, 2000).await;
    let before = balance(&bazaar.client, player).await;
    // The holidays never overlap, so a direct off-season request can be checked on any day.
    let closed = if bazaar
        .number("SELECT portrait_available('santa-avatar')::int::bigint")
        .await
        == 1
    {
        "newyear-avatar"
    } else {
        "santa-avatar"
    };
    assert!(bazaar
        .buy(player, "not-in-season", closed, 500, None)
        .await
        .is_err());
    assert_eq!(balance(&bazaar.client, player).await, before);
}

#[tokio::test]
async fn shop_code_locks_escalate_without_extending_a_live_lock() {
    let shop = Bazaar::open().await;
    let new = shop.player("Novice").await;
    let old = shop.player("Veteran").await;
    shop.sql(&format!(
        "UPDATE users SET created_at=now()-interval '10 days' WHERE id={old}"
    ))
    .await;
    for (player, hours) in [(new, 4), (old, 2)] {
        for attempt in 1..=25 {
            let code = if attempt <= 5 {
                "code_unknown"
            } else if attempt < 25 {
                "too_many_attempts"
            } else {
                "shop_codes_locked"
            };
            assert_eq!(
                shop.database.check_promotion_code(player, "GUESS").await,
                Err(refused(code))
            );
        }
        let policy = shop.database.shop_code_policy(player).await.unwrap();
        assert!(policy["lockedUntil"].is_i64());
        assert_eq!(shop.number(&format!("SELECT extract(epoch FROM locked_until-attempted_at)::bigint FROM promotion_attempts WHERE user_id={player} AND locked_until IS NOT NULL")).await,hours*3600);
        assert_eq!(
            shop.redeem(player, "command-locked", "GUESS").await,
            Err(refused("shop_codes_locked"))
        );
        assert_eq!(
            shop.database.shop_code_policy(player).await.unwrap(),
            policy
        );
    }
    shop.sql("UPDATE promotion_settings SET lock_threshold=1")
        .await;
    for duration in [8, 16, 32, 64, 128, 144, 144] {
        shop.sql(&format!("UPDATE promotion_attempts SET locked_until=now()-interval '1 minute',attempted_at=now()-interval '2 minutes' WHERE user_id={new} AND locked_until>now()")).await;
        assert_eq!(
            shop.database.check_promotion_code(new, "GUESS").await,
            Err(refused("shop_codes_locked"))
        );
        assert_eq!(shop.number(&format!("SELECT round(extract(epoch FROM locked_until-now())/3600)::bigint FROM promotion_attempts WHERE user_id={new} AND locked_until>now()")).await,duration);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rarity_caps_serialize_purchases_and_keep_the_stricter_global_supply() {
    let shop = Bazaar::open().await;
    let players = shop.players(9).await;
    shop.sql(
        "UPDATE cosmetics SET rarity='rare',stock_limit=4 WHERE code='comet-avatar';
              UPDATE config_parameters SET current_value='2' WHERE parameter_key='flex_shop.rare'",
    )
    .await;
    let offer = || async {
        shop.database
            .cosmetic_shop(players[0])
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.cosmetic.code == "comet-avatar")
            .unwrap()
            .cosmetic
            .as_json()
    };
    let owned = || async {
        shop.database
            .owned_cosmetics(players[0])
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.cosmetic.code == "comet-avatar")
            .unwrap()
            .cosmetic
            .as_json()
    };
    assert_eq!(offer().await["stockRemaining"], 2);
    let results = futures_join(
        players[1..]
            .iter()
            .map(|user| shop.buy(*user, "buy-limited", "comet-avatar", 300, None)),
    )
    .await;
    assert_eq!(
        results.iter().filter(|v| v.is_ok()).count(),
        2,
        "{results:?}"
    );
    for (user, result) in players[1..].iter().zip(results) {
        if result.is_ok() {
            assert_eq!(
                shop.buy(*user, "buy-limited", "comet-avatar", 300, None)
                    .await,
                result
            );
        } else {
            assert_eq!(result, Err(refused("cosmetic_sold_out")));
            assert_eq!(balance(&shop.client, *user).await, START);
        }
    }
    assert_eq!(offer().await["stockRemaining"], 0);
    // A non-purchase award still works, and only consumes global stock.
    shop.code(
        "BADGE-GIFT",
        "kind, reward_code",
        "'cosmetic', 'comet-avatar'",
    )
    .await;
    shop.redeem(players[0], "award-limited", "BADGE-GIFT")
        .await
        .unwrap();
    assert_eq!(owned().await, offer().await);
    shop.sql(r#"UPDATE universes SET game_settings=game_settings||'{"flex_shop.rare":"0"}'::jsonb WHERE id=1"#).await;
    let item = offer().await;
    assert_eq!(owned().await, item);
    assert_eq!(item["stockLimit"], 4);
    assert_eq!(item["stockRemaining"], 1);
    // Restoring inheritance counts historical purchases, including before a cap was lowered.
    shop.sql(
        "UPDATE universes SET game_settings=game_settings-'flex_shop.rare' WHERE id=1;
              UPDATE config_parameters SET current_value='1' WHERE parameter_key='flex_shop.rare'",
    )
    .await;
    assert_eq!(offer().await["stockRemaining"], 0);
}

#[tokio::test]
async fn rarity_caps_lower_inherited_defaults_and_keep_admin_choices_and_sales() {
    let shop = Bazaar::open().await;
    let user = shop.player("Collector").await;
    let limits = || async {
        shop.client
            .query_one(
                "SELECT ARRAY(SELECT cap FROM unnest(ARRAY['common','rare','epic','legendary'])
                 WITH ORDINALITY AS r(tier,n)
                 CROSS JOIN LATERAL cosmetic_edition($1,'comet-avatar',tier) ORDER BY n)",
                &[&user],
            )
            .await
            .unwrap()
            .get::<_, Vec<i32>>(0)
    };
    assert_eq!(limits().await, [0, 250, 75, 5]);
    let offers = shop.database.cosmetic_shop(user).await.unwrap();
    for (code, rarity, price, remaining) in [
        ("space-mate-avatar", "rare", 500, 250),
        ("programmer-socks-avatar", "epic", 800, 75),
    ] {
        let item = offers
            .iter()
            .find(|row| row.cosmetic.code == code)
            .unwrap()
            .cosmetic
            .as_json();
        assert_eq!(item["rarity"], rarity);
        assert_eq!(item["price"], price);
        assert_eq!(item["stockRemaining"], remaining);
    }
    shop.sql(r#"
        UPDATE config_parameters AS p SET current_value=t.chosen, default_value=t.old_cap
        FROM (VALUES ('flex_shop.rare','1000','1000'), ('flex_shop.epic','100','42'),
                     ('flex_shop.legendary','10','10')) AS t(key,old_cap,chosen)
        WHERE p.parameter_key=t.key;
        INSERT INTO config_change_history(parameter_id,change_kind,old_value,new_value,change_reason)
            SELECT parameter_id,'set','7','10','Custom cap' FROM config_parameters
            WHERE parameter_key='flex_shop.legendary';
        UPDATE universes SET game_settings=game_settings||'{"flex_shop.epic":"0","flex_shop.rare":"1000"}'::jsonb WHERE id=1;
        INSERT INTO cosmetic_sales(universe_id,item_code,sold) VALUES (1,'comet-avatar',251);
    "#).await;
    let step = include_str!("../../../database/sql/steps/450_cosmetic_edition_defaults.sql");
    shop.sql(step).await;
    assert_eq!(limits().await, [0, 1000, 0, 10]);
    shop.sql("UPDATE universes SET game_settings=game_settings-'flex_shop.epic'-'flex_shop.rare' WHERE id=1").await;
    assert_eq!(limits().await, [0, 250, 42, 10]);
    shop.sql(step).await;
    assert_eq!(limits().await, [0, 250, 42, 10]);
    assert_eq!(
        shop.number(
            "SELECT sold FROM cosmetic_sales WHERE universe_id=1 AND item_code='comet-avatar'"
        )
        .await,
        251
    );
    shop.sql("UPDATE config_parameters SET current_value=default_value WHERE parameter_key IN ('flex_shop.epic','flex_shop.legendary')").await;
    assert_eq!(limits().await, [0, 250, 75, 5]);
}
