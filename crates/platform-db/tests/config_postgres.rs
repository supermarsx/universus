//! Balance settings (SET-001 to SET-007).

use game_fleet::MovementSettings;
use game_moon::mechanics::MoonRules;
use platform_db::{
    load_balance_settings, AccountCreateInput, Database, SettingChangeError, SettingsError,
};
use platform_testkit::TestDatabase;

async fn admin(database: &Database) -> i32 {
    database
        .register_account_with_starting_state(AccountCreateInput {
            username: "SettingsAdmin".to_string(),
            email: "settings@example.test".to_string(),
            password_hash: "!test!".to_string(),
        })
        .await
        .expect("admin account")
        .id
        .parse()
        .unwrap()
}

#[tokio::test]
async fn galaxy_shape_inherits_until_overridden() {
    let site = TestDatabase::create().await;
    let db = site.database();
    let editor = admin(&db).await;
    let key = "gameplay.galaxy_shape";
    assert!(db
        .universe_settings(1)
        .await
        .unwrap()
        .iter()
        .any(|r| r.key == key));
    let shape = || async { db.own_account(editor).await.unwrap().unwrap().galaxy_shape };
    assert_eq!(shape().await, "flocculent");
    assert!(db.set_setting(key, "unknown", editor, None).await.is_err());
    db.set_setting(key, "observed", editor, None).await.unwrap();
    assert_eq!(shape().await, "observed");
    site.client().await.execute("UPDATE universes SET game_settings=jsonb_set(game_settings, '{gameplay.galaxy_shape}', to_jsonb('barred'::text)) WHERE id=1", &[]).await.unwrap();
    assert_eq!(shape().await, "barred");
}

#[tokio::test]
async fn funding_controls_are_explicit_and_validated() {
    let site = TestDatabase::create().await;
    let db = site.database();
    let editor = admin(&db).await;
    let initial = db.funding_settings().await.unwrap();
    assert_eq!(initial.profile, "standard");
    assert_eq!(initial.prices("EUR"), Some((vec![300, 500, 1000], 500)));
    assert_eq!(initial.prices("USD"), None);
    db.set_setting("funding.price_rates", "USD=1.105,GBP=0.85", editor, None)
        .await
        .unwrap();
    db.set_setting("funding.currencies", "USD, GBP", editor, None)
        .await
        .unwrap();
    let local = db.funding_settings().await.unwrap();
    assert_eq!(local.prices("USD"), Some((vec![332, 553, 1105], 553)));
    assert_eq!(local.prices("GBP"), Some((vec![255, 425, 850], 425)));
    assert_eq!(local.prices("EUR"), initial.prices("EUR"));
    for (key, value) in [
        ("membership_cents", "100"),
        ("suggested_cents", "100000"),
        ("currencies", "CAD"),
        ("currencies", "usd"),
        ("price_rates", "EUR=1.5"),
        ("price_rates", "USD=1,USD=2"),
        ("price_rates", ""),
    ] {
        assert!(
            matches!(
                db.set_setting(&format!("funding.{key}"), value, editor, None)
                    .await,
                Err(SettingChangeError::Invalid(_))
            ),
            "{key}"
        );
    }
    db.reset_setting_category("funding", editor, None)
        .await
        .unwrap();
    assert_eq!(initial.membership_mode, "off");
    assert_eq!(initial.suggested_cents, vec![300, 500, 1000]);
    assert!(!initial.donation_enabled && !initial.allow_custom && !initial.monthly_enabled);
    assert!(!initial.top && !initial.bottom && !initial.overview && initial.links.is_empty());
    assert!(db
        .universe_settings(1)
        .await
        .unwrap()
        .iter()
        .all(|s| s.category != "funding"));
    assert!(db
        .public_settings()
        .await
        .unwrap()
        .iter()
        .all(|s| s.category != "funding"));
    for (key, value) in [
        ("profile", "nonprofit"),
        ("membership_mode", "optional"),
        ("membership_cents", "100"),
        ("suggested_cents", "100, 100000"),
        ("starts_at", "1735689600"),
        ("ends_at", "1735689660"),
        ("top", "true"),
        ("donation_enabled", "true"),
        (
            "links",
            "Orchid | https://ko-fi.com/orchid\nGitHub | https://github.com/sponsors/orchid",
        ),
    ] {
        db.set_setting(&format!("funding.{key}"), value, editor, None)
            .await
            .unwrap();
    }
    let edited = db.funding_settings().await.unwrap();
    assert_eq!(edited.links.len(), 2);
    assert!(edited.top && !edited.bottom && !edited.overview);
    assert_eq!(
        serde_json::to_value(&edited).unwrap()["startsAt"],
        1735689600
    );
    for (key, value) in [
        ("profile", "unknown"),
        ("membership_mode", "invite"),
        ("membership_mode", " required "),
        ("membership_cents", "100001"),
        ("suggested_cents", "99,500"),
        ("suggested_cents", "100, 100"),
        ("starts_at", "1735689660"),
        ("ends_at", "1735689599"),
        ("message", "https://example.com"),
        ("links", "Patreon | https://patreon.com.example.org/orchid"),
    ] {
        assert!(
            matches!(
                db.set_setting(&format!("funding.{key}"), value, editor, None)
                    .await,
                Err(SettingChangeError::Invalid(_))
            ),
            "{key}"
        );
    }
    assert_eq!(db.funding_settings().await.unwrap(), edited);
    db.reset_setting_category("funding", editor, None)
        .await
        .unwrap();
    assert_eq!(db.funding_settings().await.unwrap(), initial);
}

#[tokio::test]
async fn planet_relocation_uses_bounded_inheritable_settings() {
    use platform_db::{relocation_settings, RelocationSettings};
    let site = TestDatabase::create().await;
    let db = site.database();
    let editor = admin(&db).await;
    let mut client = site.client().await;
    let initial = RelocationSettings {
        enabled: false,
        cost: 0,
        hours: 48,
        limit: 1,
        cooldown_hours: 0,
    };
    let scoped = db.universe_settings(1).await.unwrap();
    let tx = client.transaction().await.unwrap();
    assert_eq!(relocation_settings(&tx, 1).await.unwrap(), initial);
    assert!(relocation_settings(&tx, -1).await.is_err());
    tx.commit().await.unwrap();
    for (name, valid, invalid) in [
        ("enabled", "true", "maybe"),
        ("cost", "1000000", "1000001"),
        ("hours", "87600", "87601"),
        ("limit", "0", "0.5"),
        ("cooldown_hours", "12", "-1"),
    ] {
        let key = format!("planets.relocation_{name}");
        let row = scoped.iter().find(|row| row.key == key).unwrap();
        assert_eq!(row.category, "planets");
        assert!(!row.is_modified && row.is_editable && !row.is_public);
        assert!(matches!(
            db.set_setting(&key, invalid, editor, None).await,
            Err(SettingChangeError::Invalid(_))
        ));
        db.set_setting(&key, valid, editor, None).await.unwrap();
    }
    let global = RelocationSettings {
        enabled: true,
        cost: 1_000_000,
        hours: 87600,
        limit: 0,
        cooldown_hours: 12,
    };
    let tx = client.transaction().await.unwrap();
    assert_eq!(relocation_settings(&tx, 1).await.unwrap(), global);
    tx.execute(
        "UPDATE universes SET game_settings=game_settings || jsonb_build_object(
        'planets.relocation_cost','0','planets.relocation_hours','0') WHERE id=1",
        &[],
    )
    .await
    .unwrap();
    assert_eq!(
        relocation_settings(&tx, 1).await.unwrap(),
        RelocationSettings {
            cost: 0,
            hours: 0,
            ..global
        }
    );
    tx.execute(
        "UPDATE universes SET game_settings=game_settings || jsonb_build_object(
        'planets.relocation_cost','-1') WHERE id=1",
        &[],
    )
    .await
    .unwrap();
    assert!(relocation_settings(&tx, 1).await.is_err());
    tx.rollback().await.unwrap();
    db.reset_setting_category("planets", editor, None)
        .await
        .unwrap();
    let tx = client.transaction().await.unwrap();
    assert_eq!(relocation_settings(&tx, 1).await.unwrap(), initial);
}

#[tokio::test]
async fn helpbot_settings_are_private_scoped_and_bounded() {
    let site = TestDatabase::create().await;
    let db = site.database();
    let editor = admin(&db).await;
    let scoped = db.universe_settings(1).await.unwrap();
    for (name, initial, valid, invalid) in [
        ("helpbot_enabled", "false", vec!["true"], vec!["maybe"]),
        (
            "helpbot_questions_per_hour",
            "6",
            vec!["1", "60"],
            vec!["0", "61", "3.5"],
        ),
        (
            "helpbot_max_chars",
            "350",
            vec!["50", "800"],
            vec!["49", "801", "100.5"],
        ),
    ] {
        let key = format!("gameplay.{name}");
        let row = scoped.iter().find(|row| row.key == key).unwrap();
        assert!(row.is_editable && !row.is_public && !row.is_modified);
        assert_eq!(row.value.as_deref(), Some(initial));
        for value in invalid {
            assert!(matches!(
                db.set_setting(&key, value, editor, None).await,
                Err(SettingChangeError::Invalid(_))
            ));
        }
        for value in valid {
            db.set_setting(&key, value, editor, None).await.unwrap();
            let settings = db.universe_settings(1).await.unwrap();
            let inherited = settings.iter().find(|row| row.key == key).unwrap();
            assert_eq!(inherited.value.as_deref(), Some(value));
            assert!(!inherited.is_modified);
        }
        db.reset_setting(&key, editor, None).await.unwrap();
    }
}

#[tokio::test]
async fn shipped_defaults_match_the_rules_crates_and_the_specification() {
    let db = TestDatabase::create().await;
    let settings = db.database().balance_settings().await.expect("settings");
    assert_eq!(settings.revision, 0);
    // PLN-002 and section 7 of the specification.
    assert_eq!(
        (
            settings.economy.starting_metal,
            settings.economy.starting_crystal,
            settings.economy.starting_deuterium
        ),
        (500, 500, 0)
    );
    assert_eq!(settings.moon, MoonRules::default());
    assert_eq!(
        settings.fleet.movement(1, 100, 0),
        MovementSettings::default()
    );
    // CMB-003, CMB-007, CMB-010, CMB-011, PLN-010, SHP-009.
    let combat = &settings.combat;
    assert_eq!((combat.max_rounds, combat.rapid_fire_enabled), (6, true));
    assert_eq!((combat.loot_fraction, combat.debris_fraction), (0.5, 0.3));
    assert_eq!(combat.defense_rebuild_chance, 0.7);
    assert_eq!(
        (
            combat.damage_multiplier,
            combat.shield_multiplier,
            combat.hull_multiplier
        ),
        (1.0, 1.0, 1.0)
    );
    assert!(settings.fleet.noob_protection_enabled);
    assert_eq!(settings.fleet.noob_protection_points, 5_000);
    assert_eq!(settings.fleet.noob_protection_multiplier_milli, 5_000);
    assert_eq!(settings.economy.max_units_per_order, 10_000_000);
    assert_eq!(settings.economy.max_waiting_unit_orders, 10);
}

#[tokio::test]
async fn shipyard_limit_upgrade_preserves_custom_values_and_scoped_overrides() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let actor = admin(&database).await;
    let key = "ships.max_units_per_order";
    client.batch_execute(
        "UPDATE config_parameters SET default_value='100000', current_value='900000', max_value=1000000
         WHERE parameter_key='ships.max_units_per_order';
         UPDATE universes SET game_settings = game_settings || jsonb_build_object('ships.max_units_per_order', '100000')
         WHERE id=1;"
    ).await.unwrap();
    client
        .batch_execute(include_str!(
            "../../../database/sql/steps/390_shipyard_order_limit.sql"
        ))
        .await
        .unwrap();
    assert_eq!(
        database
            .balance_settings()
            .await
            .unwrap()
            .economy
            .max_units_per_order,
        900_000
    );
    database
        .set_setting(key, "100000000", actor, None)
        .await
        .unwrap();
    assert_eq!(
        database
            .balance_settings()
            .await
            .unwrap()
            .economy
            .max_units_per_order,
        100_000_000
    );
    for bad in ["0", "1.5", "100000001"] {
        assert!(matches!(
            database.set_setting(key, bad, actor, None).await,
            Err(SettingChangeError::Invalid(_))
        ));
    }
    database.reset_setting(key, actor, None).await.unwrap();
    assert_eq!(
        database
            .balance_settings()
            .await
            .unwrap()
            .economy
            .max_units_per_order,
        10_000_000
    );
    let scoped = database
        .universe_settings(1)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.key == key)
        .unwrap();
    assert_eq!(scoped.value.as_deref(), Some("100000"));
}

/// "Use Default" must work for every setting, so every default must be valid.
#[tokio::test]
async fn set_004_every_shipped_default_is_accepted_and_every_group_exists() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = admin(&database).await;
    let settings = database.settings(None).await.unwrap();
    // 24 of the shipped settings are retired by step 228.
    assert!(settings.len() > 60, "{}", settings.len());
    for setting in &settings {
        assert!(
            !setting.is_modified,
            "{} does not ship its default",
            setting.key
        );
        let reset = database.reset_setting(&setting.key, admin, None).await;
        if matches!(setting.category.as_str(), "branding" | "content") {
            // Public-site content requires the audited interactive staff path,
            // even for a reset to a value that is already the default.
            assert!(
                matches!(reset, Err(SettingChangeError::NotEditable)),
                "{}",
                setting.key
            );
        } else {
            reset.unwrap_or_else(|error| panic!("default of {}: {error}", setting.key));
        }
    }
    assert!(database.setting_history(None, 10).await.unwrap().is_empty());

    let categories = database.setting_categories().await.unwrap();
    for required in [
        "combat",
        "resources",
        "buildings",
        "research",
        "ships",
        "defense",
        "universe",
        "economy",
        "alliances",
        "events",
        "leaderboards",
        "moderation",
        "gameplay",
    ] {
        assert!(
            categories
                .iter()
                .any(|category| category.category == required),
            "SET-001 group {required} is missing"
        );
    }
}

#[tokio::test]
async fn set_003_004_005_a_change_reaches_other_instances_is_recorded_and_resets() {
    let db = TestDatabase::create().await;
    let first = db.database();
    let second = db.database();
    let admin = admin(&first).await;
    second
        .balance_settings()
        .await
        .expect("second instance is running");

    let saved = first
        .set_setting(
            "combat.debris_field_percentage",
            "0.450",
            admin,
            Some(" More debris "),
        )
        .await
        .expect("save");
    assert_eq!(saved.value.as_deref(), Some("0.45"));
    assert_eq!(saved.default_value.as_deref(), Some("0.3"));
    assert!(saved.is_modified);
    let seen = second.balance_settings().await.unwrap();
    assert_eq!(seen.combat.debris_fraction, 0.45);
    drop((first, second));

    let restarted = db.database();
    assert_eq!(restarted.balance_settings().await.unwrap(), seen);
    let history = restarted.setting_history(None, 10).await.unwrap();
    assert_eq!(history.len(), 1);
    let change = &history[0];
    assert_eq!(change.change_id, seen.revision);
    assert_eq!(change.key, "combat.debris_field_percentage");
    assert_eq!(change.kind, "set");
    assert_eq!(change.old_value.as_deref(), Some("0.3"));
    assert_eq!(change.new_value.as_deref(), Some("0.45"));
    assert_eq!(change.changed_by, Some(i64::from(admin)));
    assert_eq!(change.changed_by_username.as_deref(), Some("SettingsAdmin"));
    assert_eq!(change.reason.as_deref(), Some("More debris"));
    let database_now = db
        .client()
        .await
        .query_one("SELECT EXTRACT(EPOCH FROM now())::BIGINT", &[])
        .await
        .unwrap()
        .get::<_, i64>(0);
    assert!((database_now - change.changed_at_unix).abs() < 60);

    // The same value again is not a change.
    restarted
        .set_setting("combat.debris_field_percentage", "0.45", admin, None)
        .await
        .unwrap();
    let reset = restarted
        .reset_setting("combat.debris_field_percentage", admin, None)
        .await
        .expect("use default");
    assert!(!reset.is_modified);
    assert_eq!(
        restarted
            .balance_settings()
            .await
            .unwrap()
            .combat
            .debris_fraction,
        0.3
    );
    let history = restarted
        .setting_history(Some("combat.debris_field_percentage"), 10)
        .await
        .unwrap();
    assert_eq!(
        history
            .iter()
            .map(|change| change.kind.as_str())
            .collect::<Vec<_>>(),
        ["reset", "set"]
    );
}

#[tokio::test]
async fn set_002_a_refused_value_leaves_the_old_one_in_force() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = admin(&database).await;
    let before = database.balance_settings().await.unwrap();
    for (key, value) in [
        ("combat.debris_field_percentage", "1.001"),
        ("combat.debris_field_percentage", "-0.1"),
        ("combat.debris_field_percentage", "0.1234"),
        ("combat.debris_field_percentage", "NaN"),
        ("combat.debris_field_percentage", ""),
        ("combat.max_battle_rounds", "0"),
        ("combat.max_battle_rounds", "2.5"),
        ("combat.rapid_fire_enabled", "maybe"),
        ("resources.starting_metal", "1000001"),
        ("fleet.expedition_outcomes", "{"),
        // Valid alone, but above moon.max_diameter.
        ("moon.min_diameter", "12001"),
    ] {
        let refused = database.set_setting(key, value, admin, None).await;
        assert!(
            matches!(&refused, Err(SettingChangeError::Invalid(message)) if message.contains(key)),
            "{key} = {value}: {refused:?}"
        );
    }
    assert_eq!(
        database
            .set_setting("combat.unknown", "1", admin, None)
            .await,
        Err(SettingChangeError::NotFound)
    );
    assert_eq!(
        database
            .reset_setting_category("unknown", admin, None)
            .await,
        Err(SettingChangeError::NotFound)
    );
    db.client()
        .await
        .batch_execute(
            "UPDATE config_parameters SET is_editable = FALSE
             WHERE parameter_key = 'universe.max_systems'",
        )
        .await
        .unwrap();
    assert_eq!(
        database
            .set_setting("universe.max_systems", "100", admin, None)
            .await,
        Err(SettingChangeError::NotEditable)
    );
    // An unknown administrator is refused, not recorded as nobody.
    assert!(matches!(
        database
            .set_setting("combat.max_battle_rounds", "8", i32::MAX, None)
            .await,
        Err(SettingChangeError::Database(_))
    ));
    assert_eq!(database.balance_settings().await.unwrap(), before);
    assert!(database.setting_history(None, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn set_004_a_category_resets_as_a_whole_and_leaves_the_others() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = admin(&database).await;
    for (key, value) in [
        ("resources.starting_metal", "7"),
        ("resources.metal_multiplier", "2.5"),
        ("combat.max_battle_rounds", "8"),
    ] {
        database.set_setting(key, value, admin, None).await.unwrap();
    }
    let count = |categories: Vec<platform_db::SettingCategoryRow>, name: &str| {
        categories
            .into_iter()
            .find(|category| category.category == name)
            .map(|category| category.modified_count)
    };
    assert_eq!(
        count(database.setting_categories().await.unwrap(), "resources"),
        Some(2)
    );

    let reset = database
        .reset_setting_category("resources", admin, Some("back to normal"))
        .await
        .unwrap();
    assert!(reset
        .iter()
        .all(|setting| setting.category == "resources" && !setting.is_modified));
    assert_eq!(
        count(database.setting_categories().await.unwrap(), "resources"),
        Some(0)
    );
    let settings = database.balance_settings().await.unwrap();
    assert_eq!(settings.economy.starting_metal, 500);
    assert_eq!(settings.economy.metal_multiplier, 1.0);
    assert_eq!(settings.combat.max_rounds, 8);
    let recorded = database.setting_history(None, 10).await.unwrap();
    assert_eq!(
        recorded
            .iter()
            .filter(|change| change.kind == "reset")
            .count(),
        2
    );
}

#[tokio::test]
async fn secrets_are_stored_but_never_returned_or_recorded() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = admin(&database).await;
    // No setting on offer is secret since step 228; the rule stays.
    db.client()
        .await
        .batch_execute(
            "INSERT INTO config_parameters (category_id, parameter_key, parameter_name, data_type,
                                            current_value, default_value, is_secret)
             SELECT category_id, 'events.provider_password', 'Password', 'string', '', '', TRUE
             FROM config_categories WHERE category_name = 'events'",
        )
        .await
        .unwrap();
    let saved = database
        .set_setting("events.provider_password", "hunter2-secret", admin, None)
        .await
        .unwrap();
    assert!(saved.is_secret && saved.is_modified);
    assert_eq!((saved.value, saved.default_value), (None, None));
    let everything = format!(
        "{:?}{:?}",
        database.settings(None).await.unwrap(),
        database.setting_history(None, 10).await.unwrap()
    );
    assert!(!everything.contains("hunter2"));
    let client = db.client().await;
    let row = client
        .query_one(
            "SELECT (SELECT current_value FROM config_parameters
                     WHERE parameter_key = 'events.provider_password'),
                    (SELECT COUNT(*) FROM config_change_history
                     WHERE new_value LIKE '%hunter2%'),
                    (SELECT COUNT(*) FROM config_change_history)",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, &str>(0), "hunter2-secret");
    assert_eq!((row.get::<_, i64>(1), row.get::<_, i64>(2)), (0, 1));

    // SET-006: neither secrets nor security settings are marked for players.
    let public = database.public_settings().await.unwrap();
    assert!(!public.is_empty());
    for setting in public {
        assert!(!setting.is_secret);
        for private in [
            "notifications.",
            "security.",
            "moderation.",
            "gameplay.auth_",
        ] {
            assert!(
                !setting.key.starts_with(private),
                "{} is public",
                setting.key
            );
        }
    }
}

#[tokio::test]
async fn set_007_a_snapshot_never_mixes_two_changes() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = admin(&database).await;
    // Every snapshot must hold exactly the values recorded up to its revision.
    let writer = tokio::spawn({
        let database = db.database();
        async move {
            for round in 1..=40 {
                let value = format!("0.{:02}", round);
                for key in ["combat.loot_percentage", "combat.debris_field_percentage"] {
                    database
                        .set_setting(key, &value, admin, None)
                        .await
                        .unwrap();
                }
            }
        }
    });
    let mut revisions = vec![0];
    while !writer.is_finished() {
        let settings = database.balance_settings().await.unwrap();
        let history = database.setting_history(None, 500).await.unwrap();
        let at = |key: &str| {
            history
                .iter()
                .find(|change| change.change_id <= settings.revision && change.key == key)
                .map(|change| change.new_value.clone().unwrap().parse::<f64>().unwrap())
        };
        if let Some(loot) = at("combat.loot_percentage") {
            assert_eq!(settings.combat.loot_fraction, loot);
        }
        if let Some(debris) = at("combat.debris_field_percentage") {
            assert_eq!(settings.combat.debris_fraction, debris);
        }
        assert!(settings.revision >= *revisions.last().unwrap());
        revisions.push(settings.revision);
    }
    writer.await.unwrap();
    revisions.dedup();
    assert!(revisions.len() > 3, "the reader saw no change in progress");

    // Inside a transaction the caller passes its own connection.
    let mut client = db.client().await;
    let transaction = client.transaction().await.unwrap();
    let settings = load_balance_settings(&transaction).await.unwrap();
    assert_eq!(settings.combat.loot_fraction, 0.4);
}

#[tokio::test]
async fn a_damaged_or_missing_setting_is_an_error_and_can_be_repaired() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = admin(&database).await;
    let client = db.client().await;
    client
        .batch_execute(
            "UPDATE config_parameters SET current_value = 'broken'
             WHERE parameter_key IN ('combat.max_battle_rounds', 'fleet.speed_multiplier')",
        )
        .await
        .unwrap();
    assert!(matches!(
        database.balance_settings().await,
        Err(SettingsError::Invalid(_))
    ));
    for key in ["combat.max_battle_rounds", "fleet.speed_multiplier"] {
        database
            .reset_setting(key, admin, None)
            .await
            .expect("repair one at a time");
    }
    database.balance_settings().await.expect("repaired");
    client
        .batch_execute("ALTER TABLE config_parameters RENAME TO config_parameters_gone;")
        .await
        .unwrap();
    assert!(matches!(
        database.balance_settings().await,
        Err(SettingsError::Database(_))
    ));
}
