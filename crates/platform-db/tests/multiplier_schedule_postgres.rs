//! Check scheduled rules through real staff changes and player-side price,
//! duration and production reads, without waiting on the wall clock.

mod bot_support;

use bot_support::{Person, Yard};
use platform_db::{GameplayOrderContext, StaffChange};
use serde_json::{json, Value};

const SCHEDULE: &str = "gameplay.multiplier_schedule";

fn step(key: &str, by: &str, at: i64, value: f64) -> Value {
    json!({ "key": key, "by": by, "at": at, "value": value })
}

fn schedule(world: Option<i64>, value: Value) -> StaffChange {
    let key = SCHEDULE.to_owned();
    let value = value.to_string();
    match world {
        Some(universe_id) => StaffChange::SetUniverseSetting {
            universe_id,
            key,
            value,
        },
        None => StaffChange::SetSetting { key, value },
    }
}

async fn context(yard: &Yard, player: &Person) -> GameplayOrderContext {
    yard.database
        .gameplay_order_context(&player.id.to_string(), &player.planet_id.to_string())
        .await
        .unwrap()
        .unwrap()
}

async fn metal(yard: &Yard, player: &Person) -> i64 {
    yard.database
        .gameplay_resource_projection_for_user(
            &player.id.to_string(),
            &player.planet_id.to_string(),
        )
        .await
        .unwrap()
        .unwrap()
        .metal_per_hour
}

async fn scores(yard: &Yard, player: &Person, economy: i64, military: i64, research: i64) {
    yard.client.execute(
        "INSERT INTO player_scores (user_id,economy_score,military_score,research_score,total_score)
         VALUES ($1,$2,$3,$4,$2::bigint+$3::bigint+$4::bigint)
         ON CONFLICT (user_id) DO UPDATE SET economy_score=EXCLUDED.economy_score,
         military_score=EXCLUDED.military_score,research_score=EXCLUDED.research_score,total_score=EXCLUDED.total_score",
        &[&player.id, &economy, &military, &research],
    ).await.unwrap();
}

#[tokio::test]
async fn launch_age_selects_the_highest_reached_threshold_and_respects_pinned_worlds() {
    let yard = Yard::create().await;
    let player = yard.person("Orbit").await;
    yard.run("UPDATE universes SET created_at=now()-interval '30 days', launch_at=now()-interval '23 hours' WHERE id=1").await;
    yard.change(StaffChange::SetUniverseSetting {
        universe_id: 1,
        key: "buildings.time_multiplier".into(),
        value: "1.5".into(),
    })
    .await
    .unwrap();
    // Deliberately unsorted. The first step must not apply at 23 hours, even
    // though this world was created much earlier than its actual launch.
    yard.change(schedule(
        None,
        json!([
            step("buildings.time_multiplier", "days", 10, 0.5),
            step("buildings.time_multiplier", "days", 1, 2.0),
        ]),
    ))
    .await
    .unwrap();
    assert_eq!(context(&yard, &player).await.building_seconds(100.0), 150.0);
    yard.run("UPDATE universes SET launch_at=now()-interval '1 day' WHERE id=1")
        .await;
    assert_eq!(context(&yard, &player).await.building_seconds(100.0), 200.0);
    yard.run("UPDATE universes SET launch_at=now()-interval '10 days' WHERE id=1")
        .await;
    assert_eq!(context(&yard, &player).await.building_seconds(100.0), 50.0);
    yard.run("UPDATE universes SET launch_at=NULL WHERE id=1")
        .await;
    assert_eq!(context(&yard, &player).await.building_seconds(100.0), 50.0);

    // Empty local schedule is deliberately different from inheritance.
    yard.change(schedule(Some(1), json!([]))).await.unwrap();
    assert_eq!(context(&yard, &player).await.building_seconds(100.0), 150.0);
    yard.change(schedule(
        None,
        json!([step("buildings.time_multiplier", "days", 0, 3.0)]),
    ))
    .await
    .unwrap();
    assert_eq!(context(&yard, &player).await.building_seconds(100.0), 150.0);
    yard.change(StaffChange::ResetUniverseSetting {
        universe_id: 1,
        key: SCHEDULE.into(),
    })
    .await
    .unwrap();
    assert_eq!(context(&yard, &player).await.building_seconds(100.0), 300.0);
}

#[tokio::test]
async fn scores_are_personal_and_can_cross_a_threshold_in_either_direction() {
    let yard = Yard::create().await;
    let one = yard.person("Nova").await;
    let two = yard.person("Terra").await;
    yard.change(schedule(
        Some(1),
        json!([
            step("buildings.time_multiplier", "economy", 100, 2.0),
            step("buildings.time_multiplier", "economy", 200, 0.75),
            step("buildings.cost_multiplier", "military", 30, 0.5),
            step("research.time_multiplier", "research", 40, 1.25),
            step("research.cost_multiplier", "total", 170, 1.5),
        ]),
    ))
    .await
    .unwrap();
    scores(&yard, &one, 100, 30, 40).await;
    scores(&yard, &two, 99, 29, 39).await;
    let high = context(&yard, &one).await;
    assert_eq!(high.building_seconds(100.0), 200.0);
    assert_eq!(high.research_seconds(100.0), 125.0);
    assert_eq!(high.economy.building_cost_multiplier, 0.5);
    assert_eq!(high.economy.research_cost_multiplier, 1.5);
    let low = context(&yard, &two).await;
    assert_eq!(low.building_seconds(100.0), 100.0);
    assert_eq!(low.research_seconds(100.0), 100.0);
    assert_eq!(low.economy.building_cost_multiplier, 1.0);
    assert_eq!(low.economy.research_cost_multiplier, 1.0);

    scores(&yard, &one, 200, 0, 0).await;
    let changed = context(&yard, &one).await;
    assert_eq!(changed.building_seconds(100.0), 75.0);
    assert_eq!(changed.economy.building_cost_multiplier, 1.0);
    assert_eq!(changed.economy.research_cost_multiplier, 1.5);
    scores(&yard, &one, 110, 0, 0).await;
    assert_eq!(context(&yard, &one).await.building_seconds(100.0), 200.0);
    scores(&yard, &one, 90, 0, 0).await;
    assert_eq!(context(&yard, &one).await.building_seconds(100.0), 100.0);
}

#[tokio::test]
async fn timed_events_override_only_matching_keys_and_expiry_restores_personal_rules() {
    let yard = Yard::create().await;
    let one = yard.person("Andromeda").await;
    let two = yard.person("Cygnus").await;
    yard.change(schedule(
        None,
        json!([
            step("resources.production_multiplier", "total", 100, 2.0),
            step("buildings.time_multiplier", "total", 100, 0.5),
            step("research.time_multiplier", "days", 0, 2.0),
        ]),
    ))
    .await
    .unwrap();
    scores(&yard, &one, 100, 0, 0).await;
    scores(&yard, &two, 10, 0, 0).await;
    assert_eq!(metal(&yard, &one).await, 60);
    assert_eq!(metal(&yard, &two).await, 30);
    yard.run(
        r#"INSERT INTO event_rule_periods (universe_id,event_id,rule_overrides,starts_at,ends_at)
        VALUES (1,1,'{"resources.production_multiplier":"4","buildings.time_multiplier":"3"}',
            now()-interval '10 minutes',now()+interval '1 hour')"#,
    )
    .await;
    for player in [&one, &two] {
        let active = context(&yard, player).await;
        assert_eq!(active.building_seconds(100.0), 300.0);
        assert_eq!(active.research_seconds(100.0), 200.0);
        assert_eq!(metal(&yard, player).await, 120);
    }
    yard.run("UPDATE event_rule_periods SET ends_at=now()-interval '1 minute' WHERE universe_id=1 AND event_id=1").await;
    assert_eq!(context(&yard, &one).await.building_seconds(100.0), 50.0);
    assert_eq!(context(&yard, &two).await.building_seconds(100.0), 100.0);
    assert_eq!(metal(&yard, &one).await, 60);
    assert_eq!(metal(&yard, &two).await, 30);
}

#[tokio::test]
async fn rejected_schedules_leave_global_and_local_rules_intact() {
    let yard = Yard::create().await;
    let player = yard.person("Pulsar").await;
    let time = "buildings.time_multiplier";
    let good = step(time, "days", 0, 0.625);
    yard.change(schedule(None, json!([good]))).await.unwrap();
    let excessive: Vec<_> = (0..65).map(|at| step(time, "days", at, 1.0)).collect();
    for invalid in [
        json!({}),
        json!([good, good]),
        json!([good, step(time, "economy", 100, 2.0)]),
        json!([step("combat.loot_percentage", "days", 1, 0.5)]),
        json!([step(time, "unknown", 0, 1.0)]),
        json!([step(time, "days", -1, 1.0)]),
        json!([step(time, "days", 365001, 1.0)]),
        json!([step(time, "total", 9007199254740992, 1.0)]),
        json!([step(time, "total", 0, 0.0)]),
        json!([step(time, "days", 1, 0.1234)]),
        json!([step(time, "days", 1, 10.001)]),
        json!([step("resources.metal_multiplier", "days", 1, 100.001)]),
        json!(excessive),
    ] {
        for world in [None, Some(1)] {
            assert!(
                yard.change(schedule(world, invalid.clone())).await.is_err(),
                "accepted {invalid} for {world:?}"
            );
        }
    }
    // A write outside the editor must also fail the database constraints.
    for command in [
        "UPDATE config_parameters SET current_value='[{}]' WHERE parameter_key='gameplay.multiplier_schedule'",
        r#"UPDATE universes SET game_settings=game_settings || '{"gameplay.multiplier_schedule":"[{}]"}' WHERE id=1"#,
    ] {
        let rejected = yard.client.batch_execute(command).await.unwrap_err();
        assert_eq!(rejected.code(), Some(&tokio_postgres::error::SqlState::CHECK_VIOLATION));
    }
    assert_eq!(context(&yard, &player).await.building_seconds(100.0), 62.5);
}

#[tokio::test]
async fn a_score_increase_never_boosts_production_earned_before_the_crossing() {
    let yard = Yard::create().await;
    let player = yard.person("Titan").await;
    scores(&yard, &player, 99, 0, 0).await;
    yard.change(schedule(
        None,
        json!([step("resources.production_multiplier", "total", 100, 2.0)]),
    ))
    .await
    .unwrap();
    let before = yard
        .number_of(format!(
            "SELECT metal::bigint FROM planets WHERE id={}",
            player.planet_id
        ))
        .await;
    scores(&yard, &player, 100, 0, 0).await;
    // Simulate an hour away with the score threshold crossed halfway through.
    yard.run(&format!(
        "UPDATE planets SET last_resource_update=now()-interval '1 hour' WHERE id={};
        UPDATE scheduled_rate_periods SET starts_at=now()-interval '30 minutes'
        WHERE user_id={} AND ends_at='infinity'",
        player.planet_id, player.id
    ))
    .await;
    let planet = yard
        .database
        .gameplay_planet_for_user(&player.id.to_string(), &player.planet_id.to_string())
        .await
        .unwrap()
        .unwrap();
    // 30/h for half an hour, then 60/h for the other half. Allow a rounding unit.
    assert!((planet.metal - before - 45).abs() <= 1);
    assert_eq!(metal(&yard, &player).await, 60);
}

async fn scoped(yard: &Yard, key: &str) -> platform_db::SettingRow {
    yard.database
        .universe_settings(1)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.key == key)
        .unwrap()
}

// Queue polling is an operational switch. Neither a speed multiplier nor a
// temporary event should alter the interval selected by the administrator.
#[tokio::test]
async fn precise_queue_timing_inherits_until_pinned_and_rejects_non_booleans() {
    const KEY: &str = "gameplay.precise_queue_timing";
    let yard = Yard::create().await;
    let initial = scoped(&yard, KEY).await;
    assert_eq!(initial.value.as_deref(), Some("false"));
    assert_eq!(initial.default_value.as_deref(), Some("false"));
    assert_eq!(initial.data_type, "boolean");
    assert!(initial.is_editable && !initial.is_public && !initial.is_modified);
    assert!(!platform_db::event_eligible(KEY));
    let local = |value: &str| StaffChange::SetUniverseSetting {
        universe_id: 1,
        key: KEY.into(),
        value: value.into(),
    };
    assert!(yard.change(local("25")).await.is_err());
    yard.change(StaffChange::SetSetting {
        key: KEY.into(),
        value: "true".into(),
    })
    .await
    .unwrap();
    assert_eq!(scoped(&yard, KEY).await.value.as_deref(), Some("true"));
    yard.change(local("false")).await.unwrap();
    let pinned = scoped(&yard, KEY).await;
    assert!(pinned.is_modified);
    assert_eq!(pinned.value.as_deref(), Some("false"));
    assert_eq!(pinned.default_value.as_deref(), Some("true"));
    yard.change(StaffChange::ResetUniverseSetting {
        universe_id: 1,
        key: KEY.into(),
    })
    .await
    .unwrap();
    let reset = scoped(&yard, KEY).await;
    assert_eq!(reset.value.as_deref(), Some("true"));
    assert!(!reset.is_modified);
}

#[tokio::test]
async fn queue_interval_ms_validates_both_scopes_and_inherits_until_pinned() {
    const KEY: &str = "gameplay.queue_interval_ms";
    let yard = Yard::create().await;
    let initial = scoped(&yard, KEY).await;
    assert_eq!(initial.value.as_deref(), Some("25"));
    assert_eq!(initial.default_value.as_deref(), Some("25"));
    assert_eq!(initial.data_type, "number");
    assert!(
        initial.is_integer && initial.is_editable && !initial.is_public && !initial.is_modified
    );
    assert!(!platform_db::event_eligible(KEY));
    let global = |value: &str| StaffChange::SetSetting {
        key: KEY.into(),
        value: value.into(),
    };
    let local = |value: &str| StaffChange::SetUniverseSetting {
        universe_id: 1,
        key: KEY.into(),
        value: value.into(),
    };
    for bad in ["9", "250.1", "25.5", "251", "true"] {
        assert!(yard.change(global(bad)).await.is_err());
        assert!(yard.change(local(bad)).await.is_err());
    }
    yard.change(global("10")).await.unwrap();
    assert_eq!(scoped(&yard, KEY).await.value.as_deref(), Some("10"));
    yard.change(local("250")).await.unwrap();
    yard.change(global("50")).await.unwrap();
    let pinned = scoped(&yard, KEY).await;
    assert!(pinned.is_modified);
    assert_eq!(pinned.value.as_deref(), Some("250"));
    assert_eq!(pinned.default_value.as_deref(), Some("50"));
    yard.change(StaffChange::ResetUniverseSetting {
        universe_id: 1,
        key: KEY.into(),
    })
    .await
    .unwrap();
    let reset = scoped(&yard, KEY).await;
    assert_eq!(reset.value.as_deref(), Some("50"));
    assert!(!reset.is_modified);
}
