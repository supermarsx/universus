//! Production changes must not rewrite earlier income or apply twice.
mod fleet_support;

use fleet_support::World;
use platform_db::GameplayWriteError as Error;
use tokio_postgres::error::SqlState;

#[tokio::test]
async fn excavator_support_is_shared_by_level_and_throttled_with_each_mine() {
    let world = World::create().await;
    let db = &world.database;
    let user = &world.attacker.id;
    let planet = world.attacker.planet_id.to_string();
    let sql = &world.client;
    sql.batch_execute(&format!(
        "UPDATE planets SET metal = 0, crystal = 0, deuterium = 0,
            metal_mine = 6, crystal_mine = 3, deuterium_synthesizer = 1,
            solar_plant = 20, fusion_reactor = 0, excavator = 0,
            last_resource_update = clock_timestamp() WHERE id = {planet}"
    ))
    .await
    .unwrap();
    let projection = || async {
        db.gameplay_resource_projection_for_user(user, &planet)
            .await
            .unwrap()
            .unwrap()
    };
    let plain = projection().await;
    sql.batch_execute(&format!(
        "UPDATE planets SET excavator = 100,
            last_resource_update = clock_timestamp() - interval '1 hour' WHERE id = {planet}"
    ))
    .await
    .unwrap();
    let full = projection().await;
    assert_eq!(full.energy_demand, plain.energy_demand + 100);
    let base = plain.base_metal_per_hour as f64;
    let expected = base + (plain.forecast.per_hour.metal - base) * 1.10;
    assert!((full.forecast.per_hour.metal - expected).abs() < 1e-6);
    let mut rates = full.percentages.clone();
    *rates.get_mut("metal_mine").unwrap() = 0;
    *rates.get_mut("crystal_mine").unwrap() = 50;
    db.gameplay_set_production_percentages(user, &planet, &rates, "slow")
        .await
        .unwrap();
    let partial = projection().await;
    assert!((partial.forecast.stock.metal - expected).abs() < 2.0);
    assert_eq!(partial.metal_per_hour, plain.base_metal_per_hour);
    let crystal = (game_economy::crystal_mine_energy_consumption(3) + 30.0) * 0.5;
    let deuterium = game_economy::deuterium_synthesizer_energy_consumption(1) + 10.0;
    assert_eq!(partial.energy_demand, (crystal + deuterium) as i64);
    let context = db
        .gameplay_order_context(user, &planet)
        .await
        .unwrap()
        .unwrap();
    let outlook = db
        .gameplay_energy_outlook(user, &context)
        .await
        .unwrap()
        .unwrap();
    let mine = |name| outlook.mines.iter().find(|m| m.building == name).unwrap();
    assert_eq!(mine("metal_mine").energy, 0);
    assert_eq!(mine("crystal_mine").energy, crystal as i64);
    assert_eq!(mine("deuterium_synthesizer").energy, deuterium as i64);
    let crystal_base = plain.base_crystal_per_hour as f64;
    let expected = (plain.forecast.per_hour.crystal - crystal_base) * 1.10 * 0.5;
    assert!((mine("crystal_mine").per_hour - expected).abs() < 1e-6);
}

#[tokio::test]
async fn settle_then_adjust_mines_power_and_fuel_together() {
    let world = World::create().await;
    let db = &world.database;
    let user = &world.attacker.id;
    let planet = world.attacker.planet_id.to_string();
    let sql = &world.client;
    sql.batch_execute(&format!(
        "UPDATE planets SET metal = 0, crystal = 0, deuterium = 5000,
            metal_mine = 6, crystal_mine = 6, deuterium_synthesizer = 6,
            solar_plant = 20, solar_satellite = 5, fusion_reactor = 4,
            last_resource_update = clock_timestamp() WHERE id = {planet}"
    ))
    .await
    .unwrap();
    let projection = || async {
        db.gameplay_resource_projection_for_user(user, &planet)
            .await
            .unwrap()
            .unwrap()
    };
    let full = projection().await;
    assert_eq!(full.percentages.len(), 6);
    assert!(full.percentages.values().all(|n| *n == 100));
    let mut rates = full.percentages.clone();
    for (name, percentage) in [
        ("metal_mine", 0),
        ("crystal_mine", 20),
        ("deuterium_synthesizer", 40),
        ("solar_plant", 60),
        ("fusion_reactor", 80),
        ("solar_satellite", 10),
    ] {
        *rates.get_mut(name).unwrap() = percentage;
    }
    sql.batch_execute(&format!(
        "UPDATE planets SET last_resource_update = clock_timestamp() - interval '1 hour' WHERE id = {planet}"
    )).await.unwrap();
    let before = || async {
        sql.query_one("SELECT to_jsonb(p), (SELECT COUNT(*) FROM live_events WHERE event_type = 'production.changed' AND user_id = p.user_id) FROM planets p WHERE id = $1", &[&world.attacker.planet_id]).await.unwrap()
    };
    let original = before().await;
    let preview = db
        .gameplay_preview_production_percentages(user, &planet, &rates, false)
        .await
        .unwrap();
    let after = before().await;
    assert_eq!(
        original.get::<_, serde_json::Value>(0),
        after.get::<_, serde_json::Value>(0)
    );
    assert_eq!(original.get::<_, i64>(1), after.get::<_, i64>(1));
    assert!((preview.forecast.stock.metal - full.forecast.per_hour.metal).abs() < 2.0);
    let save = || db.gameplay_set_production_percentages(user, &planet, &rates, "first");
    let (a, b) = tokio::join!(save(), save());
    a.unwrap();
    b.unwrap();
    let partial = projection().await;
    assert_eq!(preview.percentages, rates);
    assert_eq!(preview.energy_supply, partial.energy_supply);
    assert_eq!(preview.energy_demand, partial.energy_demand);
    assert_eq!(preview.energy_net, partial.energy_net);
    assert_eq!(preview.forecast.per_hour, partial.forecast.per_hour);
    assert_eq!(preview.fusion_fuel_per_hour, partial.fusion_fuel_per_hour);
    assert_eq!(partial.percentages, rates);
    assert!((partial.forecast.stock.metal - full.forecast.per_hour.metal).abs() < 2.0);
    assert_eq!(partial.metal_per_hour, full.base_metal_per_hour);
    assert_eq!(partial.production_factor, 1.0);
    let context = db
        .gameplay_order_context(user, &planet)
        .await
        .unwrap()
        .unwrap();
    let outlook = db
        .gameplay_energy_outlook(user, &context)
        .await
        .unwrap()
        .unwrap();
    let mine = |name| outlook.mines.iter().find(|m| m.building == name).unwrap();
    assert_eq!(mine("metal_mine").energy, 0);
    let crystal = game_economy::crystal_mine_energy_consumption(6) * 0.2;
    let deuterium = game_economy::deuterium_synthesizer_energy_consumption(6) * 0.4;
    assert_eq!(mine("crystal_mine").energy, crystal as i64);
    assert_eq!(mine("deuterium_synthesizer").energy, deuterium as i64);
    assert_eq!(partial.energy_demand, (crystal + deuterium) as i64);
    let supply = game_economy::solar_plant_energy(20) * 0.6
        + game_economy::solar_satellite_energy_in_range(
            5,
            context.planet.temperature_min,
            context.planet.temperature,
        ) * 0.1
        + game_economy::fusion_reactor_energy(4, 0) * 0.8;
    assert_eq!(partial.energy_supply, supply as i64);
    let fuel = game_economy::fusion_reactor_deuterium_consumption(4);
    assert_eq!(partial.fusion_fuel_per_hour, (fuel * 0.8) as i64);
    let crystal_base = full.base_crystal_per_hour as f64;
    let expected = crystal_base + (full.forecast.per_hour.crystal - crystal_base) * 0.2;
    assert!((partial.forecast.per_hour.crystal - expected).abs() < 1e-6);
    let expected = (full.forecast.per_hour.deuterium + fuel) * 0.4 - fuel * 0.8;
    assert!((partial.forecast.per_hour.deuterium - expected).abs() < 1e-6);

    let mut off = rates.clone();
    off.values_mut().for_each(|n| *n = 0);
    db.gameplay_set_production_percentages(user, &planet, &off, "stop")
        .await
        .unwrap();
    save().await.unwrap();
    let stopped = projection().await;
    assert_eq!(stopped.percentages, off);
    assert_eq!(
        (
            stopped.energy_supply,
            stopped.energy_demand,
            stopped.fusion_fuel_per_hour
        ),
        (0, 0, 0)
    );
    assert_eq!(stopped.metal_per_hour, full.base_metal_per_hour);
    assert_eq!(stopped.crystal_per_hour, full.base_crystal_per_hour);
    assert_eq!(stopped.deuterium_per_hour, 0);
    assert!(matches!(
        db.gameplay_set_production_percentages(user, &planet, &off, "first")
            .await,
        Err(Error::Conflict(_))
    ));
    let count = sql.query_one("SELECT COUNT(*) FROM live_events WHERE event_type = 'production.changed' AND user_id = $1 AND payload->>'planetId' = $2", &[&world.attacker.user_id, &planet]).await.unwrap();
    assert_eq!(count.get::<_, i64>(0), 2);
}

#[tokio::test]
async fn percentages_require_a_valid_complete_set_and_an_active_owner() {
    let world = World::create().await;
    let db = &world.database;
    let user = &world.attacker.id;
    let planet = world.attacker.planet_id.to_string();
    let full = db
        .gameplay_resource_projection_for_user(user, &planet)
        .await
        .unwrap()
        .unwrap()
        .percentages;
    let mut rates = full.clone();
    for n in [-10, 5, 99, 110] {
        rates.insert("solar_plant".into(), n);
        assert!(matches!(
            db.gameplay_preview_production_percentages(user, &planet, &rates, true)
                .await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            db.gameplay_set_production_percentages(user, &planet, &rates, "invalid")
                .await,
            Err(Error::Invalid(_))
        ));
    }
    rates.remove("solar_plant");
    assert!(matches!(
        db.gameplay_set_production_percentages(user, &planet, &rates, "missing")
            .await,
        Err(Error::Invalid(_))
    ));
    rates.insert("unknown".into(), 50);
    assert!(matches!(
        db.gameplay_set_production_percentages(user, &planet, &rates, "unknown")
            .await,
        Err(Error::Invalid(_))
    ));
    for bad in [
        "ARRAY[]::INT[]",
        "ARRAY[0]",
        "ARRAY[10,20,30,40,50,51]",
        "ARRAY[10,20,30,40,50,NULL]",
    ] {
        let error = world
            .client
            .batch_execute(&format!(
                "UPDATE planets SET production_percentages = {bad} WHERE id = {planet}"
            ))
            .await
            .unwrap_err();
        assert_eq!(error.code(), Some(&SqlState::CHECK_VIOLATION));
    }
    assert_eq!(
        db.gameplay_set_production_percentages(&world.defender.id, &planet, &full, "other")
            .await,
        Err(Error::NotFound)
    );
    assert_eq!(
        db.gameplay_preview_production_percentages(&world.defender.id, &planet, &full, true)
            .await,
        Err(Error::NotFound)
    );
    world
        .client
        .execute(
            "UPDATE users SET vacation_mode = TRUE WHERE id = $1",
            &[&world.attacker.user_id],
        )
        .await
        .unwrap();
    assert!(matches!(
        db.gameplay_set_production_percentages(user, &planet, &full, "away")
            .await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        db.gameplay_preview_production_percentages(user, &planet, &full, false)
            .await,
        Err(Error::Conflict(_))
    ));
}

#[tokio::test]
async fn auto_balance_shares_power_and_preserves_generators_and_unbuilt_mines() {
    let world = World::create().await;
    let db = &world.database;
    let user = &world.attacker.id;
    let planet = world.attacker.planet_id.to_string();
    world.stock(world.attacker.planet_id, "metal_mine = 1, crystal_mine = 1, deuterium_synthesizer = 1, solar_plant = 1, solar_satellite = 0, fusion_reactor = 0, excavator = 0").await;
    let mut rates = db
        .gameplay_resource_projection_for_user(user, &planet)
        .await
        .unwrap()
        .unwrap()
        .percentages;
    rates.insert("fusion_reactor".into(), 80);
    rates.insert("solar_satellite".into(), 40);
    let manual = db
        .gameplay_preview_production_percentages(user, &planet, &rates, false)
        .await
        .unwrap();
    assert_eq!(manual.energy_net, -22);
    assert_eq!(manual.production_factor, 0.5);
    for (solar, expected) in [(100, [50, 50, 50]), (50, [30, 30, 20]), (0, [0, 0, 0])] {
        rates.insert("solar_plant".into(), solar);
        let auto = db
            .gameplay_preview_production_percentages(user, &planet, &rates, true)
            .await
            .unwrap();
        let mut wanted = rates.clone();
        for (name, value) in ["metal_mine", "crystal_mine", "deuterium_synthesizer"]
            .into_iter()
            .zip(expected)
        {
            wanted.insert(name.into(), value);
        }
        assert_eq!(auto.percentages, wanted);
        assert_eq!(auto.production_factor, 1.0);
        assert_eq!(auto.energy_net, 0);
        let manual = db
            .gameplay_preview_production_percentages(user, &planet, &wanted, false)
            .await
            .unwrap();
        assert_eq!(auto.forecast.per_hour, manual.forecast.per_hour);
    }

    // Empty tank, no synthesizer, no sunlight. Nameplate fusion output
    // cannot run the remaining mines until fuel is added.
    world.stock(world.attacker.planet_id,"deuterium_synthesizer = 0, fusion_reactor = 5, deuterium = 0, deuterium_production_remainder = 0").await;
    rates.insert("deuterium_synthesizer".into(), 70);
    let empty = db
        .gameplay_preview_production_percentages(user, &planet, &rates, true)
        .await
        .unwrap();
    assert_eq!(empty.energy_supply, 0);
    assert_eq!(empty.percentages["metal_mine"], 0);
    assert_eq!(empty.percentages["crystal_mine"], 0);
    assert_eq!(empty.percentages["deuterium_synthesizer"], 70);
    world
        .stock(world.attacker.planet_id, "deuterium = 10000")
        .await;
    let fueled = db
        .gameplay_preview_production_percentages(user, &planet, &rates, true)
        .await
        .unwrap();
    assert_eq!(fueled.percentages, rates);
    assert!(fueled.deuterium_per_hour < 0 && fueled.energy_net > 0);
}
