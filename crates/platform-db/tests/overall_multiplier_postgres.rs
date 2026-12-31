//! Exercise effective speeds via the same database entry points as player actions.

mod bot_support;

use bot_support::{Person, Yard};
use platform_db::{event_eligible, load_balance_for_user, StaffChange};

const SPEED: &str = "gameplay.overall_multiplier";
const INCOME: &str = "gameplay.overall_production";
const BUILD: &str = "gameplay.overall_construction";
const RESEARCH: &str = "gameplay.overall_research";
const FLEET: &str = "gameplay.overall_fleet";

fn local(key: &str, value: &str) -> StaffChange {
    StaffChange::SetUniverseSetting {
        universe_id: 1,
        key: key.into(),
        value: value.into(),
    }
}

async fn global(yard: &Yard, key: &str, value: &str) {
    yard.change(StaffChange::SetSetting {
        key: key.into(),
        value: value.into(),
    })
    .await
    .unwrap();
}

async fn check(
    yard: &Yard,
    player: &Person,
    production: i64,
    build: f64,
    research: f64,
    fleet: i32,
) {
    let (owner, planet) = (player.id.to_string(), player.planet_id.to_string());
    let ctx = yard
        .database
        .gameplay_order_context(&owner, &planet)
        .await
        .unwrap()
        .unwrap();
    assert!((ctx.building_seconds(100.0) - build).abs() < 1e-9);
    assert!((ctx.research_seconds(100.0) - research).abs() < 1e-9);
    assert_eq!(ctx.economy.building_cost_multiplier, 1.0);
    assert_eq!(ctx.economy.research_cost_multiplier, 1.0);
    let output = yard
        .database
        .gameplay_resource_projection_for_user(&owner, &planet)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(output.metal_per_hour, production);
    let rules = load_balance_for_user(&yard.client, player.id)
        .await
        .unwrap();
    assert_eq!(rules.fleet.speed_multiplier_milli, fleet);
}

#[tokio::test]
async fn individual_speeds_compose_with_overall_and_opt_out_separately() {
    let yard = Yard::create().await;
    let player = yard.person("Vega").await;
    check(&yard, &player, 30, 100.0, 100.0, 1000).await;
    let settings = yard.database.universe_settings(1).await.unwrap();
    for key in [SPEED, INCOME, BUILD, RESEARCH, FLEET] {
        assert!(event_eligible(key));
        let setting = settings.iter().find(|row| row.key == key).unwrap();
        assert_eq!(setting.category, "gameplay");
        assert!(setting.is_editable && setting.is_public && !setting.is_modified);
    }
    for (key, value) in [
        ("resources.production_multiplier", "1.5"),
        ("buildings.time_multiplier", "0.5"),
        ("research.time_multiplier", "3"),
        ("fleet.speed_multiplier", "1.25"),
        (SPEED, "2"),
    ] {
        global(&yard, key, value).await;
    }
    check(&yard, &player, 90, 25.0, 150.0, 2500).await;
    yard.change(local(SPEED, "0.5")).await.unwrap();
    check(&yard, &player, 22, 100.0, 600.0, 625).await;
    yard.change(local(BUILD, "false")).await.unwrap();
    yard.change(local(FLEET, "false")).await.unwrap();
    yard.change(local(SPEED, "4")).await.unwrap();
    check(&yard, &player, 180, 50.0, 75.0, 1250).await;
    yard.change(local(RESEARCH, "false")).await.unwrap();
    yard.change(local(INCOME, "false")).await.unwrap();
    check(&yard, &player, 45, 50.0, 300.0, 1250).await;
    yard.change(StaffChange::ResetUniverseSettingCategory {
        universe_id: 1,
        category: "gameplay".into(),
    })
    .await
    .unwrap();
    check(&yard, &player, 90, 25.0, 150.0, 2500).await;
    for invalid in ["0", "0.099", "2.5555", "100.001", "NaN"] {
        assert!(yard.change(local(SPEED, invalid)).await.is_err());
    }
    assert!(yard.change(local(INCOME, "maybe")).await.is_err());
}

#[tokio::test]
async fn event_overrides_replay_switches_and_factors_independently_on_offline_planets() {
    let yard = Yard::create().await;
    let player = yard.person("Rigel").await;
    let before = yard
        .number_of(format!(
            "SELECT metal::bigint FROM planets WHERE id={}",
            player.planet_id
        ))
        .await;
    global(&yard, SPEED, "2").await;
    yard.change(local(INCOME, "false")).await.unwrap();
    global(&yard, SPEED, "4").await;
    yard.run(&format!(r#"
        UPDATE planets SET last_resource_update=now()-interval '4 hours' WHERE id={};
        UPDATE production_rate_changes SET changed_at=now()-CASE
            WHEN rate='gameplay.overall_production' THEN interval '2 hours'
            WHEN value_after=2 THEN interval '3 hours' ELSE interval '1 hour' END
        WHERE universe_id=1 AND rate IN ('gameplay.overall_multiplier','gameplay.overall_production');
        INSERT INTO event_rule_periods(universe_id,event_id,rule_overrides,starts_at,ends_at) VALUES
          (1,1,'{{"gameplay.overall_production":"true"}}',now()-interval '90 minutes',now()+interval '1 hour'),
          (1,2,'{{"gameplay.overall_multiplier":"3","gameplay.overall_fleet":"false"}}',now()-interval '30 minutes',timestamptz '9999-12-31 23:59:59+00');
    "#,player.planet_id)).await;
    // 1h at 1x, 1h at 2x, then 30 minutes each at 1x, 2x, 4x and 3x.
    let planet = yard
        .database
        .gameplay_planet_for_user(&player.id.to_string(), &player.planet_id.to_string())
        .await
        .unwrap()
        .unwrap();
    assert!(
        (planet.metal - before - 240).abs() <= 1,
        "{}",
        planet.metal - before
    );
    check(&yard, &player, 90, 100.0 / 3.0, 100.0 / 3.0, 1000).await;
    yard.run("UPDATE event_rule_periods SET ends_at=now()-interval '1 second' WHERE universe_id=1")
        .await;
    check(&yard, &player, 30, 25.0, 25.0, 4000).await;
}
