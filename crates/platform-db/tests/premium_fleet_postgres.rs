//! What premium items do to fleets and battles (PRM-004, PRM-005).

mod fleet_support;

use fleet_support::{Player, World};
use platform_db::PremiumPurchaseInput;

async fn buy(world: &World, player: &Player, code: &str) {
    world
        .client
        .execute(
            "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
             VALUES ($1, $2, 10000, 0, 'test')",
            &[&world.universe_id, &player.user_id],
        )
        .await
        .unwrap();
    let price = world
        .client
        .query_one("SELECT price FROM premium_items WHERE code = $1", &[&code])
        .await
        .unwrap()
        .get(0);
    world
        .database
        .buy_premium_item(
            player.user_id,
            &PremiumPurchaseInput {
                command_id: format!("buy-{code}"),
                item_code: code.to_string(),
                price,
                planet_id: None,
                gift_to: None,
            },
        )
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fleets_are_faster_and_more() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 20")
        .await;
    world
        .research(&world.attacker, "computer_technology = 0")
        .await;
    let fly = |command: &'static str| {
        world.launch(world.mission(command, "transport", "planet", &[("small_cargo", 1)]))
    };
    let seconds = |id: String| {
        let world = &world;
        async move {
            world
                .number(&format!(
                    "SELECT duration_seconds::BIGINT FROM fleets WHERE id::TEXT = '{id}'"
                ))
                .await as f64
        }
    };
    let slow = seconds(fly("first").await.unwrap().id).await;
    assert!(fly("no-slot").await.is_err());
    buy(&world, &world.attacker, "officer-admiral").await;
    buy(&world, &world.attacker, "booster-fleet-speed").await;
    let fast = seconds(fly("second").await.unwrap().id).await;
    assert!((slow / fast - 1.3).abs() < 0.02, "{slow} {fast}");
    fly("third").await.unwrap();
    assert!(fly("fourth").await.is_err(), "two more, not three");
}

/// The loot of a raid on an undefended planet, and its stored battle.
async fn raid(world: &World, command: &str) -> (i64, serde_json::Value) {
    world
        .stock(
            world.attacker.planet_id,
            "large_cargo = 1000, deuterium = 100000000",
        )
        .await;
    world
        .stock(
            world.defender.planet_id,
            "metal = 900000, crystal = 0, deuterium = 0, last_resource_update = clock_timestamp()",
        )
        .await;
    world
        .launch(world.mission(command, "attack", "planet", &[("large_cargo", 1000)]))
        .await
        .unwrap();
    world.make_due().await;
    world.tick().await;
    let row = world
        .client
        .query_one(
            "SELECT loot_metal::BIGINT, to_jsonb(combat_reports)
             FROM combat_reports ORDER BY id DESC LIMIT 1",
            &[],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protection_saves_a_third_of_the_loot() {
    let world = World::create().await;
    let (all, _) = raid(&world, "raid-1").await;
    buy(&world, &world.defender, "booster-protection").await;
    buy(&world, &world.defender, "officer-engineer").await;
    let (protected, report) = raid(&world, "raid-2").await;
    assert!(
        (all as f64 / protected as f64 - 1.5).abs() < 0.01,
        "{all} {protected}"
    );
    let text = report.to_string();
    assert!(text.contains("\"defence_multiplier_milli\":1100"), "{text}");
}

/// Nothing is off the shelf any more, and the shop shows and sells every item.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_item_can_be_bought() {
    let world = World::create().await;
    let items = world
        .client
        .query(
            "SELECT code, category, price, active FROM premium_items ORDER BY position",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(items.len(), 17);
    for item in &items {
        let code = item.get::<_, String>("code");
        assert!(item.get::<_, bool>("active"), "{code}");
        world
            .client
            .execute(
                "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
                 VALUES ($1, $2, $3::INTEGER, 0, 'test')",
                &[
                    &world.universe_id,
                    &world.attacker.user_id,
                    &item.get::<_, i32>("price"),
                ],
            )
            .await
            .unwrap();
        let bought = world
            .database
            .buy_premium_item(
                world.attacker.user_id,
                &PremiumPurchaseInput {
                    command_id: format!("buy-{code}"),
                    item_code: code.clone(),
                    price: item.get("price"),
                    planet_id: (item.get::<_, String>("category") == "resource_pack")
                        .then_some(world.attacker.planet_id),
                    gift_to: None,
                },
            )
            .await;
        assert!(bought.is_ok(), "{code}: {bought:?}");
    }
    assert_eq!(
        world.number("SELECT COUNT(*) FROM premium_purchases").await,
        17
    );
}
