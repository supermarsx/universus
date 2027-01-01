//! Themes and own CSS through the routes (UIX-010 to UIX-012).

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use axum::Router;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};

const CURRENT: &str = "/api/themes/current";
const CHOICE: &str = "/api/themes/user/preferences";
const CSS: &str = "/api/themes/user/custom-css";

async fn get(app: &Router, player: &Actor, path: &str) -> Value {
    let (status, body) = call(app, "GET", path, player, None).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body["data"].clone()
}

async fn put(app: &Router, player: &Actor, path: &str, body: Value) -> (u16, Value) {
    let (status, body) = call(app, "PUT", path, player, Some(body)).await;
    let part = if status == StatusCode::OK {
        "data"
    } else {
        "code"
    };
    (status.as_u16(), body[part].clone())
}

#[tokio::test]
async fn review_shortcuts_require_current_permissions_and_remember_display_only() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Scout", "player").await;
    let staff = sign_in(&db, "Guide", "community_mod").await;
    let me = "/api/users/me";
    assert!(get(&app, &player, me).await["reviewTools"].is_null());
    assert!(get(&app, &player, CHOICE).await["reviewMode"].is_null());
    let highlighted = json!({"reviewMode":"highlight"});
    assert_eq!(put(&app, &player, CHOICE, highlighted.clone()).await.0, 400);
    assert_eq!(get(&app, &staff, CHOICE).await["reviewMode"], "normal");
    assert_eq!(put(&app, &staff, CHOICE, highlighted).await.0, 200);
    let (status, account) = call(&app, "GET", me, &staff, None).await;
    assert_eq!(status, StatusCode::OK);
    let data = &account["data"];
    assert_eq!(data["id"], staff.id);
    assert_eq!(data["universeId"], 1);
    assert_eq!(data, &account["user"]);
    assert_eq!(data["reviewTools"], account["reviewTools"]);
    assert_eq!(
        data["reviewTools"],
        json!({"player":true, "chat":true, "mode":"highlight"})
    );
    let (_, unchanged) = put(&app, &staff, CHOICE, json!({"chatUnread":false})).await;
    assert_eq!(unchanged["reviewMode"], "highlight");
    assert_eq!(
        put(&app, &staff, CHOICE, json!({"reviewMode":"edit"}))
            .await
            .0,
        400
    );
    db.client()
        .await
        .execute(
            "DELETE FROM staff_role_grants WHERE user_id = $1",
            &[&staff.id],
        )
        .await
        .unwrap();
    assert!(get(&app, &staff, me).await["reviewTools"].is_null());
    assert!(get(&app, &staff, CHOICE).await["reviewMode"].is_null());
}

#[tokio::test]
async fn theme_mode_infers_legacy_variants_and_persists_independently() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let first = get(&app, &player, CURRENT).await;
    assert_eq!(first["themeMode"], "dark");
    assert_eq!(first["themeInherited"], true);
    let (_, chosen) = put(&app, &player, CHOICE, json!({"themeKey":"polar-light"})).await;
    assert_eq!(chosen["themeMode"], "light");
    for mode in ["dark", "light", "auto", "planet", "local"] {
        let (status, prefs) = put(&app, &player, CHOICE, json!({"themeMode":mode})).await;
        assert_eq!(status, 200, "{prefs}");
        assert_eq!(prefs["themeMode"], mode);
        assert_eq!(prefs["themeKey"], "polar-light");
        let current = get(&router(&db), &player, CURRENT).await;
        assert_eq!(current["style"], "polar-light");
        assert_eq!(current["themeInherited"], false);
        assert_eq!(current["themeMode"], mode);
    }
    let (_, prefs) = put(
        &app,
        &player,
        CHOICE,
        json!({"themeKey":"command","motion":"always"}),
    )
    .await;
    assert_eq!(prefs["themeMode"], "local");
    assert_eq!(
        put(
            &app,
            &player,
            CHOICE,
            json!({"themeMode":"midnight","themeKey":"ember"})
        )
        .await,
        (400, json!("unknown_choice"))
    );
    assert_eq!(
        put(
            &app,
            &player,
            CHOICE,
            json!({"themeMode":"light","themeKey":"spring-dark"})
        )
        .await,
        (404, json!("theme_not_owned"))
    );
    let prefs = get(&app, &player, CHOICE).await;
    assert_eq!(prefs["themeMode"], "local");
    assert_eq!(prefs["themeKey"], "command");
    assert_eq!(get(&app, &other, CHOICE).await["themeMode"], "dark");
}

#[tokio::test]
async fn dismissing_and_restoring_notices_only_changes_that_players_hidden_hints() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Builder", "player").await;
    let other = sign_in(&db, "Miner", "player").await;
    assert_eq!(
        get(&app, &player, CURRENT).await["showForecastNotice"],
        true
    );
    let (status, chosen) = put(
        &app, &player, CHOICE, json!({"showSiloNotice":false, "showShopNotice":false, "showForecastNotice":false, "confirmQueuePayment":false, "queueForecasts":false,
          "compareForecasts":false, "motion":"reduced", "dmPrivacy":"nobody", "chatAutoScroll":false}),
    ).await;
    assert_eq!(status, 200);
    assert_eq!(chosen["showShopNotice"], false);
    assert_eq!(chosen["showSiloNotice"], false);
    assert_eq!(get(&app, &other, CURRENT).await["showSiloNotice"], true);
    assert_eq!(chosen["showForecastNotice"], false);
    assert_eq!(chosen["confirmQueuePayment"], false);
    assert_eq!(
        get(&app, &player, CURRENT).await["confirmQueuePayment"],
        false
    );
    assert_eq!(
        get(&app, &other, CURRENT).await["confirmQueuePayment"],
        true
    );
    assert_eq!(get(&app, &other, CURRENT).await["showForecastNotice"], true);
    assert_eq!(
        get(&app, &player, CURRENT).await["showForecastNotice"],
        false
    );
    let (status, reset) = put(&app, &player, CHOICE, json!({"resetDismissedNotices":true})).await;
    assert_eq!(status, 200);
    assert_eq!(reset["showShopNotice"], true);
    assert_eq!(reset["showSiloNotice"], true);
    assert_eq!(reset["showForecastNotice"], true);
    assert_eq!(reset["confirmQueuePayment"], true);
    db.database()
        .set_setting("buildings.confirm_queue_payment", "false", player.id, None)
        .await
        .unwrap();
    assert_eq!(
        get(&app, &other, CURRENT).await["confirmQueuePayment"],
        false
    );
    assert_eq!(reset["queueForecasts"], false);
    assert_eq!(reset["compareForecasts"], false);
    assert_eq!(reset["motion"], "reduced");
    assert_eq!(reset["motionAsked"], true);
    assert_eq!(reset["dmPrivacy"], "nobody");
    assert_eq!(reset["chatAutoScroll"], false);
    db.database()
        .set_setting("buildings.forecast_notice", "false", player.id, None)
        .await
        .unwrap();
    assert_eq!(
        get(&app, &player, CURRENT).await["showForecastNotice"],
        false
    );
    let (status, _) = put(&app, &player, CHOICE, json!({"showForecastNotice":true})).await;
    assert_eq!(status, 200);
    assert_eq!(
        get(&app, &player, CURRENT).await["showForecastNotice"],
        true
    );
    assert_eq!(
        get(&app, &other, CURRENT).await["showForecastNotice"],
        false
    );
}

#[tokio::test]
async fn order_end_time_inherits_until_explicitly_chosen_and_resets_independently() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Timekeeper", "player").await;
    let other = sign_in(&db, "Observer", "player").await;
    let defaults = get(&app, &player, CURRENT).await;
    assert_eq!(defaults["orderTimeDisplay"], "duration");
    assert_eq!(defaults["orderEndTime"], false);
    assert_eq!(defaults.get("orderEndTimeOverride"), Some(&json!(null)));
    let key = "buildings.order_end_time";
    db.database()
        .set_setting(key, "both", player.id, None)
        .await
        .unwrap();
    assert_eq!(
        get(&app, &player, CURRENT).await["orderTimeDisplay"],
        "both"
    );
    let (status, chosen) = put(&app, &player, CHOICE, json!({"orderDurationMode":"total"})).await;
    assert_eq!(status, 200);
    assert_eq!(chosen["orderTimeDisplay"], "total");
    assert_eq!(chosen["orderEndTimeOverride"], false);
    assert_eq!(
        put(
            &app,
            &player,
            CHOICE,
            json!({"orderDurationMode":"invalid"})
        )
        .await
        .0,
        400
    );
    let sql = db.client().await;
    sql.execute("UPDATE universes SET game_settings=game_settings || jsonb_build_object($1::text,'total') WHERE id=1", &[&key]).await.unwrap();
    assert_eq!(
        get(&app, &other, CURRENT).await["orderTimeDisplay"],
        "total"
    );
    let (_, changed) = put(&app, &player, CHOICE, json!({"orderDurationMode":"both"})).await;
    assert_eq!(changed["orderTimeDisplay"], "both");
    let (_, reset) = put(&app, &player, CHOICE, json!({"resetOrderEndTime":true})).await;
    assert_eq!(reset["orderTimeDisplay"], "total");
    sql.execute(
        "UPDATE universes SET game_settings=game_settings-$1::text WHERE id=1",
        &[&key],
    )
    .await
    .unwrap();
    db.database()
        .set_setting(key, "true", player.id, None)
        .await
        .unwrap();
    assert_eq!(get(&app, &player, CHOICE).await["orderEndTime"], true);
    let (status, chosen) = put(&app, &player, CHOICE, json!({"orderEndTime":false})).await;
    assert_eq!(status, 200);
    assert_eq!(chosen["orderEndTime"], false);
    assert_eq!(chosen["orderEndTimeOverride"], false);
    assert_eq!(get(&app, &other, CURRENT).await["orderEndTime"], true);
    let (_, unrelated) = put(
        &app,
        &player,
        CHOICE,
        json!({"resetBuildingForecasts":true}),
    )
    .await;
    assert_eq!(unrelated["orderEndTimeOverride"], false);
    let sql = db.client().await;
    sql.execute(
        "UPDATE universes SET game_settings=game_settings || jsonb_build_object($1::text,'false') WHERE id=1",
        &[&key],
    )
    .await
    .unwrap();
    assert_eq!(get(&app, &other, CURRENT).await["orderEndTime"], false);
    let (_, changed) = put(
        &app,
        &player,
        CHOICE,
        json!({"orderEndTime":true,"queueForecasts":false}),
    )
    .await;
    assert_eq!(changed["orderEndTimeOverride"], true);
    assert_eq!(get(&app, &player, CURRENT).await["orderEndTime"], true);
    let (_, reset) = put(&app, &player, CHOICE, json!({"resetOrderEndTime":true})).await;
    assert_eq!(reset.get("orderEndTimeOverride"), Some(&json!(null)));
    assert_eq!(reset["orderEndTime"], false);
    assert_eq!(reset["queueForecasts"], false);
    sql.execute(
        "UPDATE universes SET game_settings=game_settings-$1::text WHERE id=1",
        &[&key],
    )
    .await
    .unwrap();
    assert_eq!(get(&app, &player, CURRENT).await["orderEndTime"], true);
}

#[tokio::test]
async fn building_forecasts_inherit_independently_until_chosen() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Engineer", "player").await;
    let defaults = get(&app, &player, CHOICE).await;
    assert_eq!(defaults["queueForecasts"], true);
    assert_eq!(defaults["compareForecasts"], true);
    let (status, chosen) = put(&app, &player, CHOICE, json!({"queueForecasts":true})).await;
    assert_eq!(status, 200);
    assert_eq!(chosen["queueForecasts"], true);
    for key in ["buildings.queue_forecasts", "buildings.compare_forecasts"] {
        db.database()
            .set_setting(key, "false", player.id, None)
            .await
            .unwrap();
    }
    let current = get(&app, &player, CURRENT).await;
    assert_eq!(current["queueForecasts"], true);
    assert_eq!(current["compareForecasts"], false);
    let (status, changed) = put(
        &app,
        &player,
        CHOICE,
        json!({"queueForecasts":false,"compareForecasts":true}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(changed["queueForecasts"], false);
    assert_eq!(changed["compareForecasts"], true);
    assert_eq!(get(&app, &player, CURRENT).await["compareForecasts"], true);
    let (status, inherited) = put(
        &app,
        &player,
        CHOICE,
        json!({"resetBuildingForecasts":true}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(inherited["compareForecasts"], false);
    db.database()
        .set_setting("buildings.queue_forecasts", "true", player.id, None)
        .await
        .unwrap();
    assert_eq!(get(&app, &player, CURRENT).await["queueForecasts"], true);
}

#[tokio::test]
async fn floating_chat_inherits_until_each_player_chooses_and_survives_the_master_switch() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Listener", "player").await;
    let other = sign_in(&db, "Sibling", "player").await;
    let settings = db.database();
    let defaults = get(&app, &player, CHOICE).await;
    assert_eq!(defaults["chatAllowed"], true);
    assert_eq!(defaults["floatingChat"], true);
    assert_eq!(defaults["chatPosition"], "right");
    assert_eq!(defaults["chatUnread"], true);
    assert_eq!(defaults["chatAutoScroll"], true);
    assert_eq!(defaults["chatAutoScrollAllowed"], true);
    let sql = db.client().await;
    sql.batch_execute("UPDATE universes SET game_settings=game_settings||jsonb_build_object('chat.floating_position','left','chat.auto_scroll_default','false') WHERE id=1").await.unwrap();
    let local = get(&app, &player, CURRENT).await;
    assert_eq!(local["chatPosition"], "left");
    assert_eq!(local["chatAutoScroll"], false);
    sql.batch_execute("UPDATE universes SET game_settings=game_settings-'chat.floating_position'-'chat.auto_scroll_default' WHERE id=1").await.unwrap();
    assert_eq!(
        put(&app, &player, CHOICE, json!({"themeKey":"polar"}))
            .await
            .0,
        200
    );
    for (key, value) in [
        ("chat.floating_default", "false"),
        ("chat.floating_position", "left"),
        ("chat.floating_unread", "false"),
    ] {
        settings
            .set_setting(key, value, player.id, Some("Chat defaults"))
            .await
            .unwrap();
    }
    let inherited = get(&app, &player, CURRENT).await;
    assert_eq!(inherited["floatingChat"], false);
    assert_eq!(inherited["chatPosition"], "left");
    assert_eq!(inherited["chatUnread"], false);
    let (status, chosen) = put(
        &app,
        &player,
        CHOICE,
        json!({"floatingChat":true,"chatPosition":"right"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(chosen["themeKey"], "polar");
    assert_eq!(chosen["chatUnread"], false);
    let (status, resized) = put(
        &app,
        &player,
        CHOICE,
        json!({"chatDockWidth":540,"chatDockHeight":630}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(resized["chatDockHeight"], 630);
    for invalid in [
        json!({"chatDockWidth":300}),
        json!({"chatDockWidth":0,"chatDockHeight":350}),
        json!({"chatDockWidth":239,"chatDockHeight":420}),
        json!({"chatDockWidth":420,"chatDockHeight":4097}),
    ] {
        assert_eq!(put(&app, &player, CHOICE, invalid).await.0, 400);
    }
    let (status, dock) = put(&app, &player, CHOICE, json!({"chatDock":[501,0]})).await;
    assert_eq!(status, 200);
    assert_eq!(dock["chatDock"], json!([501, 0]));
    assert_eq!(get(&app, &player, CURRENT).await["chatDockWidth"], 540);
    let (_, normal) = put(
        &app,
        &player,
        CHOICE,
        json!({"chatDockWidth":0,"chatDockHeight":0}),
    )
    .await;
    assert_eq!(normal["chatDockHeight"], 0);
    assert_eq!(normal["chatDock"], json!([501, 0]));
    assert_eq!(
        get(&app, &player, CURRENT).await["chatDock"],
        json!([501, 0])
    );
    assert_eq!(
        put(&app, &player, CHOICE, json!({"chatDock":[-1,1001]}))
            .await
            .0,
        400
    );
    let (_, reset) = put(&app, &player, CHOICE, json!({"chatPosition":"right"})).await;
    assert!(reset["chatDock"].is_null());
    assert_eq!(
        put(&app, &player, CHOICE, json!({"chatAllowed":true}))
            .await
            .0,
        400
    );
    assert_eq!(
        put(
            &app,
            &player,
            CHOICE,
            json!({"chatPosition":"top","floatingChat":false})
        )
        .await
        .0,
        400
    );
    assert!(matches!(
        settings
            .set_setting("chat.floating_position", "top", player.id, None)
            .await,
        Err(platform_db::SettingChangeError::Invalid(_))
    ));
    settings
        .set_setting("chat.floating_enabled", "false", player.id, None)
        .await
        .unwrap();
    assert_eq!(get(&app, &player, CHOICE).await["chatAllowed"], false);
    assert_eq!(get(&app, &other, CURRENT).await["chatAllowed"], false);
    // Auto-scroll also applies on the full chat page with floating chat off.
    settings
        .set_setting("chat.auto_scroll_default", "false", player.id, None)
        .await
        .unwrap();
    let inherited = get(&app, &player, CURRENT).await;
    assert_eq!(inherited["chatAutoScrollAllowed"], true);
    assert_eq!(inherited["chatAutoScroll"], false);
    let (status, chosen) = put(&app, &player, CHOICE, json!({"chatAutoScroll":true})).await;
    assert_eq!(status, 200);
    assert_eq!(chosen["chatAutoScroll"], true);
    assert_eq!(
        put(&app, &player, CHOICE, json!({"chatAutoScrollAllowed":true}))
            .await
            .0,
        400
    );
    settings
        .set_setting("chat.auto_scroll_enabled", "false", player.id, None)
        .await
        .unwrap();
    let disabled = get(&app, &player, CHOICE).await;
    assert_eq!(disabled["chatAutoScrollAllowed"], false);
    assert_eq!(disabled["chatAutoScroll"], true);
    settings
        .reset_setting("chat.auto_scroll_enabled", player.id, None)
        .await
        .unwrap();
    settings
        .reset_setting("chat.floating_enabled", player.id, None)
        .await
        .unwrap();
    assert_eq!(
        put(&app, &player, CHOICE, json!({"chatUnread":true}))
            .await
            .0,
        200
    );
    assert_eq!(
        put(&app, &player, CHOICE, json!({"highContrast":true}))
            .await
            .0,
        200
    );
    let saved = get(&app, &player, CURRENT).await;
    assert_eq!(saved["chatAllowed"], true);
    assert_eq!(saved["floatingChat"], true);
    assert_eq!(saved["chatPosition"], "right");
    assert_eq!(saved["chatUnread"], true);
    assert_eq!(saved["chatAutoScroll"], true);
    assert_eq!(saved["chatAutoScrollAllowed"], true);
    assert_eq!(saved["style"], "polar");
    let untouched = get(&app, &other, CHOICE).await;
    assert_eq!(untouched["floatingChat"], false);
    assert_eq!(untouched["chatPosition"], "left");
    assert_eq!(untouched["chatUnread"], false);
    assert_eq!(untouched["chatAutoScroll"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_theme_is_free_or_owned() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let app = router(&db);
    let player = sign_in(&db, "Painter", "player").await;

    let first = get(&app, &player, CHOICE).await;
    assert_eq!(first["themeKey"], "command");
    assert_eq!(first["themes"].as_array().unwrap().len(), 8);
    assert_eq!(
        (&first["motion"], &first["motionAsked"]),
        (&json!("auto"), &json!(false))
    );

    for key in [
        "command-light",
        "polar-light",
        "ember-light",
        "verdant-light",
        "command",
    ] {
        let (status, chosen) = put(&app, &player, CHOICE, json!({"themeKey": key})).await;
        assert_eq!(status, 200);
        assert_eq!(chosen["themeKey"], key);
        assert_eq!(get(&app, &player, CURRENT).await["style"], key);
    }
    for unknown in ["matrix-complete", "solstice", "", "polar; "] {
        let answer = put(&app, &player, CHOICE, json!({"themeKey": unknown})).await;
        assert_eq!(answer, (404, json!("theme_not_owned")), "{unknown}");
    }
    let (status, _) = put(
        &app,
        &player,
        CHOICE,
        json!({"themeKey": "ember", "reduceMotion": true}),
    )
    .await;
    assert_eq!(status, 200);
    // One change leaves the others alone.
    let (_, answer) = put(&app, &player, CHOICE, json!({"highContrast": true})).await;
    assert_eq!(answer["themeKey"], "ember");
    let look = get(&app, &player, CURRENT).await;
    let shortcuts = json!({"overview":"o","buildings":"b","research":"r","shipyard":"s","fleet":"f",
                           "galaxy":"g","messages":"m","alliance":"a","chat":"c","leaderboard":"l",
        "defences":"d","missiles":"i","moons":"u","reports":"p","simulator":"t","notifications":"n",
        "marketplace":"k","achievements":"h","players":"y","shop":"w","matrix-shop":"x","vacation":"v"});
    let mut expected = json!({"style": "ember", "themeMode": "dark", "highContrast": true, "motion": "reduced", "motionAsked": true,
               "reduceMotion": true, "pageHeader": "large", "backdrop": "auto", "customCss": "",
               "chatAllowed":true,"floatingChat":true,"chatPosition":"right","chatDock":null,"chatDockWidth":0,"chatDockHeight":0,"chatUnread":true,
               "queueForecasts":true,"compareForecasts":true,"showForecastNotice":true,"confirmQueuePayment":true,"showSiloNotice":true,"showShopNotice":true,
               "keyboardNavigation":false,"keyboardNavigationAllowed":true,"keyboardInherited":true,
               "sidebarAllowed":true,"sidebarMode":"fixed","themeInherited":false,
               "sidebarItems":{"hidden":[],"order":[]},
               "notificationPopup":true,"notificationPopupAllowed":true,"notificationPopupInherited":true,
               "keyboardDefaults":shortcuts,"keyboardKeys":shortcuts,
               "chatAutoScroll":true,"chatAutoScrollAllowed":true});
    expected["orderTimeDisplay"] = json!("duration");
    expected["orderEndTime"] = json!(false);
    expected["orderEndTimeOverride"] = Value::Null;
    assert_eq!(look, expected);
    // UIX-027: "as my device" is an answer, too, and nobody asks again.
    let (_, answer) = put(&app, &player, CHOICE, json!({"motion": "auto"})).await;
    assert_eq!(
        (
            &answer["motion"],
            &answer["motionAsked"],
            &answer["reduceMotion"]
        ),
        (&json!("auto"), &json!(true), &json!(false))
    );
    // UIX-026 to UIX-028: each is chosen alone, and only what there is.
    for (name, chosen) in [
        ("pageHeader", "small"),
        ("motion", "always"),
        ("backdrop", "weak"),
    ] {
        let (status, answer) = put(&app, &player, CHOICE, json!({name: chosen})).await;
        assert_eq!((status, &answer[name]), (200, &json!(chosen)));
        let answer = put(&app, &player, CHOICE, json!({name: "huge"})).await;
        assert_eq!(answer, (400, json!("unknown_choice")), "{name}");
    }
    let look = get(&app, &player, CURRENT).await;
    assert_eq!(
        (&look["pageHeader"], &look["motion"], &look["backdrop"]),
        (&json!("small"), &json!("always"), &json!("weak"))
    );
    assert_eq!(look["style"], "ember");

    sql.execute(
        "INSERT INTO player_cosmetics (user_id, cosmetic_code, kind, source)
         VALUES ($1, 'matrix-complete', 'theme', 'purchase'),
                ($1, 'architect-theme', 'theme', 'matrix')",
        &[&player.id],
    )
    .await
    .unwrap();
    let (status, answer) = put(
        &app,
        &player,
        CHOICE,
        json!({"themeKey": "architect-theme"}),
    )
    .await;
    assert_eq!(
        (status, &answer["themeKey"]),
        (200, &json!("architect-theme"))
    );
    assert_eq!(answer["themes"].as_array().unwrap().len(), 10);
    // The same as putting it on in the shop, and the other way round.
    let (status, _) = call(
        &app,
        "POST",
        "/api/shop-enhanced/my-cosmetics/wear",
        &player,
        Some(json!({"cosmetic": "matrix-complete"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        get(&app, &player, CURRENT).await["style"],
        "matrix-complete"
    );
    let (_, answer) = put(&app, &player, CHOICE, json!({"themeKey": "polar"})).await;
    assert_eq!(answer["themeKey"], "polar");
    let worn: i64 = sql
        .query_one("SELECT COUNT(*) FROM player_cosmetics WHERE worn", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(worn, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn own_css_is_filtered_and_reaches_only_its_owner() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let app = router(&db);
    let owner = sign_in(&db, "Owner", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let source = ".panel{color:gold;position:fixed}\ninput[value^=a]{background:url(//evil.test)}";
    let (status, saved) = put(&app, &owner, CSS, json!({"css": source, "enabled": true})).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["customCss"], source);
    assert_eq!(saved["removed"].as_array().unwrap().len(), 2, "{saved}");
    assert_eq!(saved["removed"][1]["reason"], "selector");
    let applied = get(&app, &owner, CURRENT).await["customCss"].clone();
    let applied = applied.as_str().unwrap();
    assert!(applied.contains(".game-skin.game-skin .panel{color:gold;}"));
    assert!(!applied.contains("evil") && !applied.contains("fixed"));

    assert_eq!(get(&app, &other, CURRENT).await["customCss"], "");
    assert_eq!(get(&app, &other, CSS).await["customCss"], "");
    // Naming somebody else does nothing.
    let path = format!("{CURRENT}?userId={}", owner.id);
    assert_eq!(get(&app, &other, &path).await["customCss"], "");
    let (status, _) = put(
        &app,
        &other,
        CSS,
        json!({"css": "p{color:red}", "enabled": true, "userId": owner.id}),
    )
    .await;
    assert_eq!(status, 400);

    // What came into the table another way is filtered as well.
    sql.execute(
        "UPDATE theme_preferences SET custom_css = '@import ''//evil.test''; html{color:red}'
         WHERE user_id = $1",
        &[&owner.id],
    )
    .await
    .unwrap();
    assert_eq!(get(&app, &owner, CURRENT).await["customCss"], "");

    let (_, off) = put(&app, &owner, CSS, json!({"css": source, "enabled": false})).await;
    assert_eq!(
        (&off["enabled"], &off["customCss"]),
        (&json!(false), &json!(source))
    );
    assert_eq!(get(&app, &owner, CURRENT).await["customCss"], "");

    let long = "a".repeat(32 * 1024 + 1);
    let refused = put(&app, &owner, CSS, json!({"css": long, "enabled": true})).await;
    assert_eq!(refused, (400, json!("custom_css_too_large")));

    // Only the trigger is tested here; `privacy_postgres.rs` has the erasure.
    sql.batch_execute(&format!(
        "ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent;
         ALTER TABLE users DISABLE TRIGGER USER;
         ALTER TABLE users ENABLE TRIGGER users_forget_look;
         UPDATE users SET privacy_erased_at = now() WHERE id = {};",
        owner.id
    ))
    .await
    .unwrap();
    let left: i64 = sql
        .query_one(
            "SELECT COUNT(*) FROM theme_preferences WHERE user_id = $1",
            &[&owner.id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
}

#[tokio::test]
async fn one_matrix_purchase_unlocks_both_styles_of_only_that_family() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let buyer = sign_in(&db, "Season", "player").await;
    let sql = db.client().await;
    sql.execute(
        "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind)
         SELECT universe_id, id, 3000, 0, 'test' FROM users WHERE id = $1",
        &[&buyer.id],
    )
    .await
    .unwrap();
    let offers = get(&app, &buyer, "/api/shop-enhanced/cosmetics").await;
    for family in [
        "spring",
        "summer",
        "autumn",
        "winter",
        "oled",
        "terminal",
        "underground",
        "heroes",
        "pop",
    ] {
        let item = offers
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["code"] == format!("{family}-dark"))
            .unwrap();
        assert_eq!(item["price"], 3000);
        assert_eq!(item["rarity"], "legendary");
        assert_eq!(item["owned"], false);
        assert!(!offers
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["code"] == format!("{family}-light")));
    }
    for key in ["spring-light", "spring-dark"] {
        assert_eq!(
            put(&app, &buyer, CHOICE, json!({"themeKey":key})).await,
            (404, json!("theme_not_owned"))
        );
    }
    let body = json!({"commandId":"spring-purchase","cosmetic":"spring-dark","price":3000});
    let (status, answer) = call(
        &app,
        "POST",
        "/api/shop-enhanced/purchases",
        &buyer,
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let prefs = get(&app, &buyer, CHOICE).await;
    let catalog = prefs["themes"].as_array().unwrap();
    assert_eq!(catalog.len(), 10);
    for key in ["ember", "spring-light", "spring-dark", "spring-light"] {
        if key != "ember" {
            assert!(catalog
                .iter()
                .any(|item| item["owned"] == true && item["style"] == key && item["key"] == key));
        }
        let (status, prefs) = put(&app, &buyer, CHOICE, json!({"themeKey":key})).await;
        assert_eq!(status, 200, "{prefs}");
        assert_eq!(prefs["themeKey"], key);
        assert_eq!(
            prefs["themeMode"],
            if key.ends_with("-light") {
                "light"
            } else {
                "dark"
            }
        );
        assert_eq!(get(&app, &buyer, CURRENT).await["style"], key);
    }
    for key in ["summer-light", "matrix-complete"] {
        assert_eq!(
            put(&app, &buyer, CHOICE, json!({"themeKey":key})).await.0,
            404
        );
    }
    assert_eq!(get(&app, &buyer, CURRENT).await["style"], "spring-light");
    let (status, _) = call(
        &app,
        "POST",
        "/api/shop-enhanced/my-cosmetics/take-off",
        &buyer,
        Some(json!({"kind":"theme"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(get(&app, &buyer, CURRENT).await["style"], "ember");
    let (status, _) = call(
        &app,
        "POST",
        "/api/shop-enhanced/my-cosmetics/wear",
        &buyer,
        Some(json!({"cosmetic":"spring-dark"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(get(&app, &buyer, CURRENT).await["style"], "spring-dark");
    sql.execute(
        "DELETE FROM player_cosmetics WHERE user_id = $1",
        &[&buyer.id],
    )
    .await
    .unwrap();
    assert_eq!(get(&app, &buyer, CURRENT).await["style"], "ember");
}

#[tokio::test]
async fn staff_badges_require_both_an_active_grant_and_an_explicit_choice() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let actor = sign_in(&db, "Observer", "player").await;
    let look = get(&app, &actor, CHOICE).await;
    assert_eq!(look["dmPrivacy"], "everyone");
    assert_eq!(look["showStaffBadge"], false);
    assert_eq!(look["staffBadgeStyle"], "role");
    assert!(look["eligibleStaffBadge"].is_null());
    assert!(look["eligibleStaffRole"].is_null());
    for invalid in [
        json!({"dmPrivacy":"staff"}),
        json!({"showStaffBadge":true}),
        json!({"eligibleStaffBadge":"admin"}),
        json!({"eligibleStaffRole":"superadmin"}),
        json!({"staffBadgeStyle":"staff"}),
        json!({"staffBadgeStyle":"group"}),
        json!({"staffBadgeStyle":"role"}),
        json!({"staffBadgePlaces":["global"]}),
    ] {
        assert_eq!(put(&app, &actor, CHOICE, invalid).await.0, 400);
    }
    let client = db.client().await;
    for (name, role, label) in [
        ("ModOne", "mod", "moderator"),
        ("CommunityOne", "community_mod", "moderator"),
        ("HelperOne", "support", "support"),
        ("ModTwo", "super_mod", "moderator"),
        ("LyraPrime", "game_master", "admin"),
        ("SeniorMaster", "super_game_master", "admin"),
        ("AdminOne", "superadmin", "admin"),
    ] {
        let staff = sign_in(&db, name, role).await;
        let badge = || async {
            client
                .query_one("SELECT visible_staff_badge($1)", &[&staff.id])
                .await
                .unwrap()
                .get::<_, Option<String>>(0)
        };
        assert_eq!(badge().await, None);
        let defaults = get(&app, &staff, CHOICE).await;
        assert_eq!(defaults["eligibleStaffRole"], role);
        assert_eq!(defaults["eligibleStaffBadge"], label);
        assert_eq!(defaults["staffBadgeStyle"], "role");
        let (status, chosen) = put(
            &app,
            &staff,
            CHOICE,
            json!({"showStaffBadge":true, "dmPrivacy":"nobody"}),
        )
        .await;
        assert_eq!(status, 200, "{chosen}");
        assert_eq!(chosen["eligibleStaffBadge"], label);
        assert_eq!(chosen["eligibleStaffRole"], role);
        assert_eq!(chosen["staffBadgeStyle"], "role");
        assert_eq!(badge().await.as_deref(), Some(role));
        for invalid in [
            json!({"staffBadgeStyle":"superadmin"}),
            json!({"staffBadgeStyle":"moderator"}),
            json!({"staffBadgeStyle":"<b>admin</b>"}),
            json!({"eligibleStaffRole":"superadmin"}),
        ] {
            assert_eq!(put(&app, &staff, CHOICE, invalid).await.0, 400);
        }
        for (style, expected) in [("group", label), ("staff", "staff"), ("role", role)] {
            let (status, saved) = put(&app, &staff, CHOICE, json!({"staffBadgeStyle":style})).await;
            assert_eq!(status, 200, "{saved}");
            assert_eq!(saved["staffBadgeStyle"], style);
            assert_eq!(saved["eligibleStaffBadge"], label);
            assert_eq!(saved["eligibleStaffRole"], role);
            assert_eq!(badge().await.as_deref(), Some(expected));
        }
        let (_, updated) = put(&app, &staff, CHOICE, json!({"chatUnread":true})).await;
        assert_eq!(updated["dmPrivacy"], "nobody");
        assert_eq!(updated["showStaffBadge"], true);
        assert_eq!(updated["staffBadgeStyle"], "role");
        assert_eq!(
            updated["staffBadgePlaces"],
            json!(["global", "trade", "help", "alliance"])
        );
        for places in [json!(["bogus"]), json!(["global", "global"])] {
            assert_eq!(
                put(&app, &staff, CHOICE, json!({"staffBadgePlaces":places}))
                    .await
                    .0,
                400
            );
        }
        let (status, changed) = put(
            &app,
            &staff,
            CHOICE,
            json!({"staffBadgePlaces":["help","profile"]}),
        )
        .await;
        assert_eq!(status, 200, "{changed}");
        assert_eq!(changed["staffBadgePlaces"], json!(["help", "profile"]));
        for place in [
            "global",
            "help",
            "trade",
            "alliance",
            "profile",
            "messages",
            "leaderboard",
        ] {
            let shown: Option<String> = client
                .query_one("SELECT visible_staff_badge($1,$2)", &[&staff.id, &place])
                .await
                .unwrap()
                .get(0);
            assert_eq!(
                shown.as_deref(),
                matches!(place, "help" | "profile").then_some(role)
            );
        }
        assert_eq!(badge().await, None);
        let (status, off) = put(&app, &staff, CHOICE, json!({"showStaffBadge":false})).await;
        assert_eq!(status, 200, "{off}");
        assert_eq!(off["showStaffBadge"], false);
        assert_eq!(off["staffBadgePlaces"], json!(["help", "profile"]));
        assert!(client
            .query_one("SELECT visible_staff_badge($1,'help'::text)", &[&staff.id])
            .await
            .unwrap()
            .get::<_, Option<String>>(0)
            .is_none());
        assert_eq!(badge().await, None);
        if role == "super_mod" {
            put(
                &app,
                &staff,
                CHOICE,
                json!({"showStaffBadge":true,"staffBadgePlaces":["global","trade","help","alliance"]}),
            )
            .await;
            assert_eq!(badge().await.as_deref(), Some(role));
            db.grant_staff_role(staff.id, "mod").await;
            assert_eq!(badge().await.as_deref(), Some("super_mod"));
            client.execute(
                "DELETE FROM staff_role_grants WHERE user_id = $1 AND role_id = (SELECT id FROM roles WHERE name = 'super_mod')",
                &[&staff.id],
            ).await.unwrap();
            assert_eq!(badge().await.as_deref(), Some("mod"));
            client
                .execute(
                    "DELETE FROM staff_role_grants WHERE user_id = $1",
                    &[&staff.id],
                )
                .await
                .unwrap();
            assert_eq!(badge().await, None);
        }
    }
}

#[tokio::test]
async fn notification_popup_follows_live_policy_until_overridden_or_reset() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Pilot", "player").await;
    let second = sign_in(&db, "Observer", "player").await;
    let database = db.database();
    let check = |look: &Value, value: bool, allowed: bool, inherited: bool| {
        assert_eq!(look["notificationPopup"], value);
        assert_eq!(look["notificationPopupAllowed"], allowed);
        assert_eq!(look["notificationPopupInherited"], inherited);
    };
    check(&get(&app, &player, CURRENT).await, true, true, true);
    let (status, chosen) = put(&app, &player, CHOICE, json!({"notificationPopup":false})).await;
    assert_eq!(status, 200, "{chosen}");
    check(&chosen, false, true, false);
    let (_, other) = put(&app, &player, CHOICE, json!({"themeKey":"polar"})).await;
    check(&other, false, true, false);
    for bad in [json!("false"), json!(1), json!({})] {
        assert_eq!(
            put(&app, &player, CHOICE, json!({"notificationPopup":bad}))
                .await
                .0,
            400
        );
    }
    let scope = database.universe_settings(1).await.unwrap();
    for key in [
        "navigation.notification_popup_enabled",
        "navigation.notification_popup_default",
    ] {
        assert!(scope.iter().any(|entry| entry.key == key));
        database
            .set_setting(key, "false", player.id, None)
            .await
            .unwrap();
    }
    check(&get(&app, &second, CHOICE).await, false, false, true);
    let (_, saved) = put(&app, &player, CHOICE, json!({"notificationPopup":true})).await;
    check(&saved, true, false, false);
    let (_, reset) = put(&app, &player, CHOICE, json!({"notificationPopup":null})).await;
    check(&reset, false, false, true);
    assert_eq!(reset["themeKey"], "polar");
    db.client().await.execute("UPDATE universes SET game_settings=game_settings ||
        jsonb_build_object('navigation.notification_popup_enabled','true','navigation.notification_popup_default','true') WHERE id=1",&[]).await.unwrap();
    check(&get(&app, &player, CURRENT).await, true, true, true);
}

#[tokio::test]
async fn desktop_sidebar_respects_universe_policy_and_preserves_personal_choices() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Pilot", "player").await;
    let other = sign_in(&db, "Observer", "player").await;
    let database = db.database();
    let key = "navigation.sidebar_enabled";
    assert!(database
        .universe_settings(1)
        .await
        .unwrap()
        .iter()
        .any(|entry| entry.key == key));
    for path in [CURRENT, CHOICE] {
        let defaults = get(&app, &player, path).await;
        assert_eq!(defaults["sidebarAllowed"], true);
        assert_eq!(defaults["sidebarMode"], "fixed");
        assert_eq!(defaults["sidebarItems"], json!({"hidden":[],"order":[]}));
    }
    let items = json!({"hidden":["/reports"],"order":["/fleet","/reports","/account/settings","/account/appearance"]});
    let (status, saved) = put(&app, &player, CHOICE, json!({"sidebarItems":items})).await;
    assert_eq!(status, 200);
    assert_eq!(saved["sidebarItems"], items);
    for mode in ["manual", "auto"] {
        let (status, saved) = put(&app, &player, CHOICE, json!({"sidebarMode":mode})).await;
        assert_eq!(status, 200);
        assert_eq!(saved["sidebarMode"], mode);
        assert_eq!(saved["sidebarItems"], items);
        assert_eq!(get(&app, &player, CURRENT).await["sidebarMode"], mode);
    }
    assert_eq!(get(&app, &other, CURRENT).await["sidebarMode"], "fixed");
    assert_eq!(
        get(&app, &other, CURRENT).await["sidebarItems"],
        json!({"hidden":[],"order":[]})
    );
    let too_many = (0..101).map(|id| format!("/item-{id}")).collect::<Vec<_>>();
    for rejected in [
        json!(null),
        json!({}),
        json!({"hidden":[]}),
        json!({"hidden":[],"order":[],"extra":true}),
        json!({"hidden":[],"order":too_many}),
        json!({"hidden":too_many,"order":[]}),
        json!({"hidden":["/account/settings"],"order":[]}),
        json!({"hidden":["/account/appearance"],"order":[]}),
        json!({"hidden":["/chat","/chat"],"order":[]}),
        json!({"hidden":[],"order":["/chat","/chat"]}),
        json!({"hidden":[null],"order":[]}),
        json!({"hidden":false,"order":[]}),
    ] {
        assert_eq!(
            put(&app, &player, CHOICE, json!({"sidebarItems":rejected})).await,
            (400, json!("unknown_choice")),
            "{rejected}"
        );
    }
    for path in [
        "https://example.test",
        "//outside",
        "/../x",
        "/a//b",
        "/a%2fb",
        "/a?x",
        "/a#x",
        "chat",
        "/a\\b",
    ] {
        assert_eq!(
            put(
                &app,
                &player,
                CHOICE,
                json!({"sidebarItems":{"order":[path],"hidden":[]}})
            )
            .await
            .0,
            400,
            "{path}"
        );
    }
    assert_eq!(
        put(&app, &player, CHOICE, json!({"sidebarMode":"unknown"})).await,
        (400, json!("unknown_choice"))
    );
    assert_eq!(
        put(&app, &player, CHOICE, json!({"sidebarAllowed":true}))
            .await
            .0,
        400
    );
    database
        .set_setting(key, "false", player.id, None)
        .await
        .unwrap();
    let (_, hidden) = put(&app, &player, CHOICE, json!({"highContrast":true})).await;
    assert_eq!(hidden["sidebarAllowed"], false);
    assert_eq!(hidden["sidebarMode"], "fixed");
    assert_eq!(hidden["sidebarItems"], json!({"hidden":[],"order":[]}));
    assert_eq!(
        put(
            &app,
            &player,
            CHOICE,
            json!({"sidebarItems":{"hidden":["/shop"],"order":[]}})
        )
        .await
        .0,
        400
    );
    assert_eq!(
        put(&app, &player, CHOICE, json!({"sidebarMode":"manual"})).await,
        (400, json!("unknown_choice"))
    );
    let sql = db.client().await;
    sql.execute("UPDATE universes SET game_settings=game_settings || jsonb_build_object($1::text,'true') WHERE id=1",&[&key]).await.unwrap();
    let restored = get(&app, &player, CURRENT).await;
    assert_eq!(restored["sidebarMode"], "auto");
    assert_eq!(restored["sidebarItems"], items);
    assert_eq!(restored["sidebarAllowed"], true);
    assert_eq!(restored["highContrast"], true);
    sql.execute(
        "UPDATE universes SET game_settings=game_settings - $1::text WHERE id=1",
        &[&key],
    )
    .await
    .unwrap();
    assert_eq!(get(&app, &player, CURRENT).await["sidebarMode"], "fixed");
    database
        .set_setting(key, "true", player.id, None)
        .await
        .unwrap();
    assert_eq!(get(&app, &player, CHOICE).await["sidebarMode"], "auto");
    let (_, saved) = put(&app, &player, CHOICE, json!({"sidebarMode":"fixed"})).await;
    assert_eq!(saved["sidebarMode"], "fixed");
    let empty = json!({"hidden":[],"order":[]});
    assert_eq!(
        put(&app, &player, CHOICE, json!({"sidebarItems":empty}))
            .await
            .0,
        200
    );
    assert_eq!(get(&app, &player, CURRENT).await["sidebarItems"], empty);
}

#[tokio::test]
async fn keyboard_navigation_is_opt_in_and_resets_to_live_universe_defaults() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Pilot", "player").await;
    let second = sign_in(&db, "Observer", "player").await;
    let database = db.database();
    let defaults = get(&app, &player, CURRENT).await;
    assert_eq!(defaults["keyboardNavigation"], false);
    assert_eq!(defaults["keyboardNavigationAllowed"], true);
    assert_eq!(defaults["keyboardInherited"], true);
    let mut keys = defaults["keyboardKeys"].clone();
    assert_eq!(keys["overview"], "o");
    assert_eq!(keys.as_object().unwrap().len(), 22);
    assert_eq!(keys["matrix-shop"], "x");
    keys["matrix-shop"] = json!("");
    keys["reports"] = json!("");
    keys["overview"] = json!("3");
    let (status, saved) = put(
        &app,
        &player,
        CHOICE,
        json!({"keyboardNavigation":true,"keyboardKeys":keys}),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["keyboardInherited"], false);
    assert_eq!(saved["keyboardKeys"], keys);
    for invalid in ["r", "R", " ", "ctrl", "#"] {
        let mut bad = keys.clone();
        bad["overview"] = json!(invalid);
        assert!(database
            .set_setting(
                "navigation.keyboard_keys",
                &bad.to_string(),
                player.id,
                None
            )
            .await
            .is_err());
        assert_eq!(
            put(
                &app,
                &player,
                CHOICE,
                json!({"keyboardNavigation":false,"keyboardKeys":bad})
            )
            .await,
            (400, json!("unknown_choice"))
        );
    }
    assert_eq!(
        put(
            &app,
            &player,
            CHOICE,
            json!({"keyboardKeys":{"custom":"x"}})
        )
        .await
        .0,
        400
    );
    database
        .set_setting("navigation.keyboard_enabled", "false", player.id, None)
        .await
        .unwrap();
    keys["overview"] = json!("e");
    database
        .set_setting(
            "navigation.keyboard_keys",
            &keys.to_string(),
            player.id,
            None,
        )
        .await
        .unwrap();
    let (_, saved) = put(&app, &player, CHOICE, json!({"themeKey":"polar"})).await;
    assert_eq!(saved["keyboardNavigationAllowed"], false);
    assert_eq!(saved["keyboardNavigation"], true);
    assert_eq!(saved["keyboardKeys"]["overview"], "3");
    let untouched = get(&app, &second, CHOICE).await;
    assert_eq!(untouched["keyboardNavigation"], false);
    assert_eq!(untouched["keyboardKeys"], keys);
    let scope = database.universe_settings(1).await.unwrap();
    for key in ["navigation.keyboard_enabled", "navigation.keyboard_keys"] {
        assert!(scope.iter().any(|entry| entry.key == key));
    }
    keys["overview"] = json!("z");
    db.client().await.execute("UPDATE universes SET game_settings=game_settings || jsonb_build_object('navigation.keyboard_enabled','true','navigation.keyboard_keys',$1::text) WHERE id=1",&[&keys.to_string()]).await.unwrap();
    let current = get(&router(&db), &player, CURRENT).await;
    assert_eq!(current["keyboardNavigationAllowed"], true);
    assert_eq!(current["keyboardDefaults"], keys);
    assert_eq!(current["keyboardKeys"]["overview"], "3");
    let (_, reset) = put(&app, &player, CHOICE, json!({"keyboardKeys":{}})).await;
    assert_eq!(reset["keyboardKeys"], keys);
    assert_eq!(reset["keyboardInherited"], true);
    assert_eq!(reset["keyboardNavigation"], true);
    db.client().await.execute("UPDATE universes SET game_settings=game_settings - 'navigation.keyboard_keys' WHERE id=1",&[]).await.unwrap();
    assert_eq!(
        get(&app, &player, CURRENT).await["keyboardKeys"]["overview"],
        "e"
    );
}
