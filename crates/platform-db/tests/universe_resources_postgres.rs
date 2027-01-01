//! Settings written through the staff session and read by a separate game instance.

mod bot_support;

use bot_support::Yard;
use game_economy::Building;
use platform_db::{
    AccountCreateInput, Database, GameplayPlanetRow, GameplayQueueInput, GameplayWriteError,
    StaffChange,
};

const METAL: &str = "resources.starting_metal";
const TIME: &str = "buildings.time_multiplier";
const RATE: &str = "resources.production_multiplier";

async fn setup() -> (Yard, Database) {
    let office = Yard::create().await;
    office
        .run(
            "INSERT INTO universes (id, name, speed, registration_open)
                VALUES (2, 'Sibling', 1, TRUE)",
        )
        .await;
    let game = office.db.database();
    (office, game)
}

async fn home(game: &Database, name: &str, universe_id: i64) -> GameplayPlanetRow {
    let account = game
        .register_account_in_universe(
            AccountCreateInput {
                username: name.into(),
                email: format!("{name}@example.test"),
                password_hash: "!test!".into(),
            },
            Some(universe_id),
        )
        .await
        .unwrap();
    let planet = game
        .gameplay_planets_for_user(&account.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(planet.universe_id, universe_id);
    planet
}

async fn local(office: &Yard, key: &str, value: &str) {
    office
        .change(StaffChange::SetUniverseSetting {
            universe_id: 1,
            key: key.into(),
            value: value.into(),
        })
        .await
        .unwrap();
}

async fn global(office: &Yard, key: &str, value: &str) {
    office
        .change(StaffChange::SetSetting {
            key: key.into(),
            value: value.into(),
        })
        .await
        .unwrap();
}

async fn seconds(game: &Database, planet: &GameplayPlanetRow) -> f64 {
    game.gameplay_order_context(&planet.user_id, &planet.id)
        .await
        .unwrap()
        .unwrap()
        .building_seconds(100.0)
}

#[tokio::test]
async fn starting_stock_and_build_times_follow_their_own_universe() {
    let (office, game) = setup().await;
    let first = home(&game, "First", 1).await;
    let sibling = home(&game, "Sibling", 2).await;
    assert_eq!(seconds(&game, &first).await, 100.0);
    local(&office, METAL, "900").await;
    local(&office, TIME, "2").await;
    assert_eq!(home(&game, "Local", 1).await.metal, 900);
    assert_eq!(home(&game, "Elsewhere", 2).await.metal, 500);
    assert_eq!(seconds(&game, &first).await, 200.0);
    assert_eq!(seconds(&game, &sibling).await, 100.0);

    global(&office, METAL, "700").await;
    global(&office, TIME, "3").await;
    assert_eq!(home(&game, "Pinned", 1).await.metal, 900);
    assert_eq!(home(&game, "Inherited", 2).await.metal, 700);
    assert_eq!(seconds(&game, &first).await, 200.0);
    assert_eq!(seconds(&game, &sibling).await, 300.0);

    office
        .change(StaffChange::ResetUniverseSetting {
            universe_id: 1,
            key: METAL.into(),
        })
        .await
        .unwrap();
    assert_eq!(home(&game, "Reset", 1).await.metal, 700);
    assert_eq!(seconds(&game, &first).await, 200.0);
    office
        .change(StaffChange::ResetUniverseSettingCategory {
            universe_id: 1,
            category: "buildings".into(),
        })
        .await
        .unwrap();
    assert_eq!(seconds(&game, &first).await, 300.0);
    global(&office, TIME, "4").await;
    assert_eq!(seconds(&game, &first).await, 400.0);
    assert_eq!(seconds(&game, &sibling).await, 400.0);
}

#[tokio::test]
async fn moon_capacity_and_the_actual_order_use_the_same_local_limit() {
    let (office, game) = setup().await;
    let first = home(&game, "First", 1).await;
    let sibling = home(&game, "Sibling", 2).await;
    office
        .run(
            "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter,
                        total_fields, lunar_base, metal, crystal, deuterium)
                SELECT id, user_id, universe_id, 'Moon', 5000, 4, 1, 900000, 900000, 900000
                FROM planets",
        )
        .await;
    local(&office, "moon.fields_per_lunar_base", "7").await;
    local(&office, "moon.max_lunar_base", "1").await;
    for (planet, total, full) in [(first, 8, true), (sibling, 4, false)] {
        let moon = game
            .moons_for_user(&planet.user_id)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(moon.fields.total, total);
        let id = moon.id.to_string();
        let context = game
            .moon_order_context(&planet.user_id, &id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            context.building_refusal(Building::LunarBase).is_some(),
            full
        );
        let cost = Building::LunarBase.cost(2).unwrap();
        let result = game
            .moon_enqueue_building(
                &id,
                &GameplayQueueInput {
                    user_id: planet.user_id,
                    planet_id: planet.id,
                    item_type: Building::LunarBase.key().into(),
                    target_level: Some(2),
                    quantity: None,
                    metal_cost: cost.metal,
                    crystal_cost: cost.crystal,
                    deuterium_cost: cost.deuterium,
                    energy_required: 0,
                    duration_seconds: 30,
                },
            )
            .await;
        if full {
            assert!(
                matches!(result, Err(GameplayWriteError::Conflict(reason)) if reason.contains("at most level 1"))
            );
        } else {
            result.expect("the sibling still permits level two");
        }
    }
}

/// Move both the last reading and every rate boundary back by the same hour.
async fn hour(office: &Yard) {
    office
        .run(
            "UPDATE planets SET last_resource_update = last_resource_update - INTERVAL '1 hour';
                UPDATE production_rate_changes SET changed_at = changed_at - INTERVAL '1 hour'",
        )
        .await;
}

#[tokio::test]
async fn owned_planets_settle_in_one_write_with_independent_clocks_and_carry() {
    let (office, game) = setup().await;
    let first = home(&game, "Settler", 1).await;
    let owner = &first.user_id;
    office.run(&format!(
        "UPDATE planets SET metal=100, crystal=200, deuterium=300,
             deuterium_production_remainder=0.125,
             last_resource_update=clock_timestamp()-INTERVAL '2 hours' WHERE user_id={owner};
         INSERT INTO planets (user_id,universe_id,name,galaxy,system,position,
                              metal,crystal,deuterium,deuterium_production_remainder,last_resource_update)
         SELECT {owner},1,'Colony',7,n,7,400,500,600,0.625,clock_timestamp()-INTERVAL '1 hour'
         FROM generate_series(1,100) n
         WHERE NOT EXISTS (SELECT FROM planets WHERE universe_id=1 AND galaxy=7 AND system=n AND position=7)
         LIMIT 1;
         CREATE FUNCTION check_stock_batch() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             IF current_setting('universus.settled',true) = 'yes' THEN
                 RAISE EXCEPTION 'more than one stock update in the transaction';
             END IF;
             PERFORM set_config('universus.settled','yes',true);
             RETURN NULL;
         END $$;
         CREATE TRIGGER check_stock_batch AFTER UPDATE OF metal_production_remainder ON planets
         FOR EACH STATEMENT EXECUTE FUNCTION check_stock_batch();"
    )).await;
    let preview = platform_db::looking_only(game.gameplay_planets_with_resources(owner))
        .await
        .unwrap();
    assert_eq!(preview.resources.len(), 2);
    let total = format!("SELECT SUM(metal)::BIGINT FROM planets WHERE user_id={owner}");
    assert_eq!(office.number(&total).await, 500);
    let read = game.gameplay_planets_with_resources(owner).await.unwrap();
    assert_eq!(read.planets.len(), 2);
    for planet in &read.planets {
        let expected = if planet.id == first.id {
            (160, 230, 300)
        } else {
            (430, 515, 600)
        };
        assert_eq!((planet.metal, planet.crystal, planet.deuterium), expected);
        assert_eq!(read.resources[&planet.id].metal_per_hour, 30);
    }
    assert_eq!(office.number(&total).await, 590);
    let carried = office
        .number(&format!(
            "SELECT COUNT(*) FROM planets WHERE user_id={owner}
           AND deuterium_production_remainder=CASE WHEN id={} THEN 0.125 ELSE 0.625 END
           AND last_resource_update > clock_timestamp()-INTERVAL '1 minute'",
            first.id
        ))
        .await;
    assert_eq!(carried, 2);
    let account = game
        .gameplay_account_resources(owner)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (account.metal, account.crystal, account.deuterium),
        (590, 745, 900)
    );
}

#[tokio::test]
async fn event_rates_do_not_leak_across_time_or_universes() {
    let (office, game) = setup().await;
    let first = home(&game, "First", 1).await;
    let sibling = home(&game, "Sibling", 2).await;
    hour(&office).await;
    local(&office, RATE, "2").await;
    hour(&office).await;
    office
        .run(
            r#"
        INSERT INTO event_rule_periods (universe_id,event_id,rule_overrides,starts_at,ends_at)
        VALUES (1,1,'{"resources.production_multiplier":"4"}',
                   now()-interval '90 minutes',now()-interval '30 minutes'),
               (1,1,'{"resources.production_multiplier":"4"}',
                   now()-interval '15 minutes',now()+interval '1 hour');
    "#,
        )
        .await;
    // The local change happens during the first override, then applies
    // during the gap. The second activation is still running.
    for (planet, gain, rate) in [(first, 30 * 6, 120), (sibling, 60, 30)] {
        let current = game
            .gameplay_planet_for_user(&planet.user_id, &planet.id)
            .await
            .unwrap()
            .unwrap();
        assert!((current.metal - planet.metal - gain).abs() <= 1);
        let projection = game
            .gameplay_resource_projection_for_user(&planet.user_id, &planet.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(projection.metal_per_hour, rate);
    }
}

#[tokio::test]
async fn offline_planets_earn_each_hour_at_the_rate_then_in_force() {
    let (office, game) = setup().await;
    let first = home(&game, "First", 1).await;
    let sibling = home(&game, "Sibling", 2).await;
    hour(&office).await;
    local(&office, RATE, "4").await;
    hour(&office).await;
    global(&office, RATE, "2").await;
    hour(&office).await;
    office
        .change(StaffChange::ResetUniverseSettingCategory {
            universe_id: 1,
            category: "resources".into(),
        })
        .await
        .unwrap();
    hour(&office).await;
    global(&office, RATE, "3").await;
    hour(&office).await;

    for (planet, hours) in [(first, 1 + 4 + 4 + 2 + 3), (sibling, 1 + 1 + 2 + 2 + 3)] {
        let current = game
            .gameplay_planet_for_user(&planet.user_id, &planet.id)
            .await
            .unwrap()
            .unwrap();
        let earned = current.metal - planet.metal;
        assert!(
            (earned - 30 * hours).abs() <= 1,
            "universe {} earned {earned}",
            planet.universe_id
        );
        let projection = game
            .gameplay_resource_projection_for_user(&planet.user_id, &planet.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(projection.metal_per_hour, 90);
    }
}

#[tokio::test]
async fn acs_controls_inherit_global_rules_until_pinned_and_reset_together() {
    let (office, game) = setup().await;
    let defaults = game.balance_settings().await.unwrap().fleet;
    assert!(
        defaults.acs_enabled
            && defaults.acs_attack_enabled
            && defaults.acs_defend_enabled
            && defaults.acs_pacts_enabled
    );
    assert_eq!(
        (
            defaults.acs_max_hold_seconds,
            defaults.acs_max_holding_fleets
        ),
        (172800, 15)
    );
    assert_eq!(defaults.acs_max_invitations, 32);
    let controls = [
        ("fleet.acs_max_invitations", "32", "1"),
        ("fleet.acs_enabled", "true", "false"),
        ("fleet.acs_attack_enabled", "true", "false"),
        ("fleet.acs_defend_enabled", "true", "false"),
        ("fleet.acs_pacts_enabled", "true", "false"),
        ("fleet.acs_max_hold_seconds", "172800", "60"),
        ("fleet.acs_max_holding_fleets", "15", "1"),
        ("fleet.acs_max_participants", "5", "3"),
        ("fleet.acs_max_delay_percent", "30", "10"),
        ("fleet.depot_deuterium_per_hour", "10000", "0"),
    ];
    for (key, default, override_value) in controls {
        local(&office, key, override_value).await;
        let local = game
            .universe_settings(1)
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.key == key)
            .unwrap();
        assert_eq!(local.category, "acs");
        assert!(local.is_editable && local.is_public && local.is_modified);
        assert_eq!(local.value.as_deref(), Some(override_value));
        assert_eq!(local.default_value.as_deref(), Some(default));
        let (_, public) = game.public_settings_for(2).await.unwrap();
        assert_eq!(
            public
                .iter()
                .find(|r| r.key == key)
                .unwrap()
                .value
                .as_deref(),
            Some(default)
        );
    }
    for (key, bad) in [
        ("fleet.acs_max_invitations", "0"),
        ("fleet.acs_max_invitations", "33"),
        ("fleet.acs_max_invitations", "1.5"),
        ("fleet.acs_enabled", "maybe"),
        ("fleet.acs_max_holding_fleets", "16"),
        ("fleet.acs_max_hold_seconds", "59"),
        ("fleet.acs_max_hold_seconds", "172801"),
        ("fleet.acs_max_holding_fleets", "1.5"),
    ] {
        assert!(office
            .change(StaffChange::SetUniverseSetting {
                universe_id: 1,
                key: key.into(),
                value: bad.into()
            })
            .await
            .is_err());
    }
    global(&office, "fleet.acs_max_hold_seconds", "7200").await;
    let hold = |rows: Vec<platform_db::SettingRow>| {
        rows.into_iter()
            .find(|r| r.key == "fleet.acs_max_hold_seconds")
            .unwrap()
            .value
            .unwrap()
    };
    assert_eq!(hold(game.public_settings_for(1).await.unwrap().1), "60");
    assert_eq!(hold(game.public_settings_for(2).await.unwrap().1), "7200");
    office
        .change(StaffChange::ResetUniverseSettingCategory {
            universe_id: 1,
            category: "acs".into(),
        })
        .await
        .unwrap();
    let reset = game.universe_settings(1).await.unwrap();
    assert!(reset
        .iter()
        .filter(|r| r.category == "acs")
        .all(|r| !r.is_modified));
    assert_eq!(hold(reset), "7200");
}

#[tokio::test]
async fn account_age_settings_are_bounded_and_inherited_per_universe() {
    let (office, game) = setup().await;
    let keys = [
        "access.attack_min_age_hours",
        "access.chat_min_age_hours",
        "access.trade_min_age_hours",
    ];
    for key in keys {
        let row = game
            .universe_settings(1)
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.key == key)
            .unwrap();
        assert_eq!(row.category, "account_age");
        assert_eq!(row.value.as_deref(), Some("0"));
        for value in ["-1", "2.5", "8761"] {
            assert!(office
                .change(StaffChange::SetUniverseSetting {
                    universe_id: 1,
                    key: key.into(),
                    value: value.into(),
                })
                .await
                .is_err());
        }
        local(&office, key, "8").await;
        global(&office, key, "24").await;
        for (world, expected) in [(1, "8"), (2, "24")] {
            let row = game
                .universe_settings(world)
                .await
                .unwrap()
                .into_iter()
                .find(|row| row.key == key)
                .unwrap();
            assert_eq!(row.value.as_deref(), Some(expected));
            assert_eq!(row.default_value.as_deref(), Some("24"));
        }
    }
    office
        .change(StaffChange::ResetUniverseSettingCategory {
            universe_id: 1,
            category: "account_age".into(),
        })
        .await
        .unwrap();
    let rows = game.universe_settings(1).await.unwrap();
    for key in keys {
        assert_eq!(
            rows.iter()
                .find(|row| row.key == key)
                .unwrap()
                .value
                .as_deref(),
            Some("24")
        );
    }
}
