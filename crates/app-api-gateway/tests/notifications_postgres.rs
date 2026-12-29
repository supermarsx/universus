//! Notification routes on PostgreSQL.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use serde_json::json;
use signed_in::{call, router, sign_in};

use platform_testkit::TestDatabase;

const LIST: &str = "/api/notifications";

#[tokio::test]
async fn a_notification_is_created_listed_and_read_once_across_instances() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let admin = sign_in(&db, "Admin", "superadmin").await;

    let message = json!({
        "userId": player.id, "type": "under_attack", "title": "Attack", "message": "Incoming."
    });
    let (status, _) = call(&app, "POST", LIST, &player, Some(message.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(&app, "POST", LIST, &admin, Some(message)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["delivered"], true);
    let created = &body["data"]["notification"];
    assert_eq!(created["type"], "under_attack");
    assert_eq!(created["category"], "combat");
    assert_eq!(created["priority"], 5);
    let read = format!("{LIST}/{}/read", created["id"]);

    // A second gateway, or the same one after a restart.
    let app = router(&db);
    let (_, body) = call(&app, "GET", LIST, &player, None).await;
    assert_eq!(body["data"][0], *created);
    let (_, body) = call(&app, "GET", LIST, &other, None).await;
    assert_eq!(body["data"], json!([]));

    let (status, _) = call(&app, "POST", &read, &other, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for already_read in [false, true] {
        let (status, body) = call(&app, "POST", &read, &player, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["alreadyRead"], already_read);
    }
    let count = format!("{LIST}/unread-count");
    let (_, body) = call(&app, "GET", &count, &player, None).await;
    assert_eq!(body["data"]["unreadCount"], 0);
    let (_, body) = call(
        &app,
        "GET",
        &format!("{LIST}?unreadOnly=true"),
        &player,
        None,
    )
    .await;
    assert_eq!(body["data"], json!([]));

    for (payload, expected) in [
        (
            json!({ "userId": player.id, "type": "no_such_type", "title": "T", "message": "M" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "userId": player.id, "type": "under_attack", "title": " ", "message": "M" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "userId": 999_999, "type": "under_attack", "title": "T", "message": "M" }),
            StatusCode::NOT_FOUND,
        ),
        (json!({ "title": "T" }), StatusCode::BAD_REQUEST),
    ] {
        let (status, _) = call(&app, "POST", LIST, &admin, Some(payload.clone())).await;
        assert_eq!(status, expected, "{payload}");
    }
}

#[tokio::test]
async fn a_type_that_is_switched_off_is_not_delivered() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    let admin = sign_in(&db, "Admin", "superadmin").await;
    let preferences = format!("{LIST}/preferences");

    let (_, body) = call(&app, "GET", &preferences, &player, None).await;
    let returned = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["type"] == "fleet_returned")
        .unwrap()
        .clone();
    assert_eq!(returned["group"], "fleet_and_combat");
    assert_eq!(returned["inApp"], true);
    for channel in ["sound", "browser", "email", "sms"] {
        assert_eq!(returned[channel], false, "{channel}");
    }

    let own = format!("{preferences}/fleet_returned");
    let (status, body) = call(&app, "PUT", &own, &player, Some(json!({ "inApp": false }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["inApp"], false);
    let message = json!({
        "userId": player.id, "type": "fleet_returned", "title": "Home", "message": "Back."
    });
    let (status, body) = call(&app, "POST", LIST, &admin, Some(message)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["data"],
        json!({ "delivered": false, "reason": "preferences" })
    );
    let (_, body) = call(&app, "GET", LIST, &player, None).await;
    assert_eq!(body["data"], json!([]));

    for (type_name, payload, expected) in [
        (
            "security_notice",
            json!({ "inApp": false }),
            StatusCode::CONFLICT,
        ),
        ("combat", json!({ "inApp": false }), StatusCode::NOT_FOUND),
        (
            "fleet_returned",
            json!({ "minPriority": 6 }),
            StatusCode::BAD_REQUEST,
        ),
        ("fleet_returned", json!({}), StatusCode::BAD_REQUEST),
    ] {
        let uri = format!("{preferences}/{type_name}");
        let (status, _) = call(&app, "PUT", &uri, &player, Some(payload.clone())).await;
        assert_eq!(status, expected, "{type_name} {payload}");
    }
}

#[tokio::test]
async fn notifications_high_volume_create_flow_stays_consistent() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    let admin = sign_in(&db, "Admin", "superadmin").await;

    // The router is not `Sync`, so the writers share this thread.
    let writers = tokio::task::LocalSet::new();
    for writer in 0..10 {
        let (app, admin, user_id) = (app.clone(), admin.clone(), player.id);
        writers.spawn_local(async move {
            for number in 0..10 {
                let message = json!({
                    "userId": user_id, "type": "system_announcement",
                    "title": format!("Notice {writer}.{number}"), "message": "Load"
                });
                let (status, _) = call(&app, "POST", LIST, &admin, Some(message)).await;
                assert_eq!(status, StatusCode::OK);
            }
        });
    }
    writers.await;
    let count = format!("{LIST}/unread-count");
    let (_, body) = call(&app, "GET", &count, &player, None).await;
    assert_eq!(body["data"]["unreadCount"], 100);

    // Two windows mark everything read at the same time: each row once.
    let read_all = format!("{LIST}/read-all");
    let ((_, one), (_, two)) = tokio::join!(
        call(&app, "POST", &read_all, &player, None),
        call(&app, "POST", &read_all, &player, None)
    );
    let updated = |body: &serde_json::Value| body["data"]["updated"].as_u64().unwrap();
    assert_eq!(updated(&one) + updated(&two), 100);
}

#[tokio::test]
async fn a_failing_query_is_a_503() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    db.client()
        .await
        .batch_execute("ALTER TABLE notifications RENAME TO notifications_away")
        .await
        .unwrap();
    for (method, uri) in [
        ("GET", LIST.to_string()),
        ("GET", format!("{LIST}/unread-count")),
        ("POST", format!("{LIST}/1/read")),
        ("POST", format!("{LIST}/read-all")),
    ] {
        let (status, body) = call(&app, method, &uri, &player, None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {uri}");
        assert!(body.get("data").is_none());
    }
}

#[tokio::test]
async fn notification_pages_survive_new_entries_and_read_boundary_with_timestamp_ties() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let sql = db.client().await;
    let insert = |range: &str| {
        format!("INSERT INTO notifications (user_id, notification_type_id, title, message, created_at)
        SELECT {}, (SELECT id FROM notification_types WHERE type_name='under_attack'), 'n'||g, 'test',
               TIMESTAMP '2026-01-01 11:22:33.123456'+ (g/2)*INTERVAL '1 microsecond'
        FROM generate_series({range}) g",player.id)
    };
    sql.batch_execute(&insert("1,6")).await.unwrap();
    let url = format!("{LIST}?paged=true&limit=2&unreadOnly=true");
    let (status, body) = call(&app, "GET", &url, &player, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let page = &body["data"];
    assert_eq!(page["items"][0]["title"], "n6");
    assert_eq!(page["items"][1]["title"], "n5");
    let read = format!("{LIST}/{}/read", page["items"][1]["id"]);
    assert_eq!(
        call(&app, "POST", &read, &player, None).await.0,
        StatusCode::OK
    );
    sql.batch_execute(&insert("7,9")).await.unwrap();
    let older = format!("{url}&before={}", page["nextCursor"].as_str().unwrap());
    assert_eq!(
        call(&app, "GET", &older, &other, None).await.1["data"]["items"],
        json!([])
    );
    let (_, body) = call(&app, "GET", &older, &player, None).await;
    let page = &body["data"];
    assert_eq!(page["items"][0]["title"], "n4");
    assert_eq!(page["items"][1]["title"], "n3");
    let older = format!("{url}&before={}", page["nextCursor"].as_str().unwrap());
    let (_, body) = call(&app, "GET", &older, &player, None).await;
    let page = &body["data"];
    assert_eq!(page["items"][0]["title"], "n2");
    assert_eq!(page["items"][1]["title"], "n1");
    assert!(page["nextCursor"].is_null());
    for bad in ["missing", "9:0", "9223372036854775807:1"] {
        assert_eq!(
            call(&app, "GET", &format!("{url}&before={bad}"), &player, None)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn notification_presets_are_personal_and_preserve_delivery_choices() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Pilot", "player").await;
    let other = sign_in(&db, "Observer", "player").await;
    let path = "/api/notifications/preferences";
    let (status, _) = call(
        &app,
        "PUT",
        &format!("{path}/fleet_returned"),
        &player,
        Some(json!({"browser":true,"minPriority":3})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for group in [json!("unknown"), json!(null)] {
        let (status, _) = call(
            &app,
            "PUT",
            path,
            &player,
            Some(json!({"channel":"email","enabled":true,"group":group})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (status, body) = call(
        &app,
        "PUT",
        path,
        &player,
        Some(json!({"channel":"email","enabled":true,"group":"fleet_and_combat"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = body["data"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["group"] == "fleet_and_combat"));
    assert!(rows.iter().any(|r| r["group"] != "fleet_and_combat"));
    for row in rows {
        assert_eq!(row["email"], row["group"] == "fleet_and_combat");
    }
    let (status, _) = call(
        &app,
        "PUT",
        path,
        &player,
        Some(json!({"channel":"email","enabled":false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for preset in [
        "quiet",
        "everything",
        "balanced",
        "essentials",
        "standard",
        "default",
    ] {
        let (status, body) = call(&app, "PUT", path, &player, Some(json!({"preset":preset}))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let rows = body["data"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|r| r["inherited"] == (preset == "default")));
        let returned = rows.iter().find(|r| r["type"] == "fleet_returned").unwrap();
        assert_eq!(returned["browser"], true);
        assert_eq!(returned["minPriority"], 3);
        assert_eq!(returned["sound"], preset == "everything");
        assert_eq!(returned["inApp"], !matches!(preset, "quiet" | "essentials"));
        assert!(rows
            .iter()
            .all(|r| r["mandatory"] != true || r["inApp"] == true));
    }
    for bad in [
        json!({"preset":"unknown"}),
        json!({"preset":"quiet","userId":other.id}),
    ] {
        assert_eq!(
            call(&app, "PUT", path, &player, Some(bad)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (_, body) = call(&app, "GET", path, &other, None).await;
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["inherited"] == true && r["browser"] == false));
}

#[tokio::test]
async fn notification_folders_search_and_delete_are_personal() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let admin = sign_in(&db, "Admin", "superadmin").await;
    let (_,body)=call(&app,"POST",LIST,&admin,Some(json!({"userId":player.id,"type":"under_attack","title":"Raid","message":"Incoming 50%!"}))).await;
    let id = body["data"]["notification"]["id"].as_i64().unwrap();
    for action in ["archive", "restore", "delete"] {
        assert_eq!(
            call(
                &app,
                "POST",
                &format!("{LIST}/{id}/{action}?userId={}", player.id),
                &other,
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    for (action, folder, expected) in [
        ("", "false", 1),
        ("archive", "true", 1),
        ("restore", "false", 1),
        ("archive", "true", 1),
        ("delete", "true", 0),
    ] {
        if !action.is_empty() {
            assert_eq!(
                call(
                    &app,
                    "POST",
                    &format!("{LIST}/{id}/{action}"),
                    &player,
                    None
                )
                .await
                .0,
                StatusCode::OK
            );
        }
        for (term, count) in [("RAID", expected), ("50%25", expected), ("absent", 0)] {
            let (_, response) = call(
                &app,
                "GET",
                &format!("{LIST}?paged=true&archived={folder}&search={term}"),
                &player,
                None,
            )
            .await;
            assert_eq!(response["data"]["items"].as_array().unwrap().len(), count);
        }
        if folder == "true" {
            assert_eq!(
                call(&app, "GET", LIST, &player, None).await.1["data"],
                json!([])
            );
            assert_eq!(
                call(&app, "GET", &format!("{LIST}/unread-count"), &player, None)
                    .await
                    .1["data"]["unreadCount"],
                0
            );
        }
    }
}

#[tokio::test]
async fn browser_notifications_are_personal_and_respect_universe_policy() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let path = "/api/notifications/browser";
    let defaults = json!({"allowed":true,"enabled":false,"backgroundOnly":true,"showPreview":false,
        "previewAllowed":true,"silent":true,"minPriority":1,"cooldownSeconds":0,
        "minCooldownSeconds":0,"priorityFloor":1,"promptAllowed":true,"promptDismissed":false});
    let channel = "/api/notifications/preferences/fleet_returned";
    let (status, _) = call(&app, "PUT", channel, &player, Some(json!({"browser":true}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        call(&app, "GET", path, &player, None).await.1["data"],
        defaults
    );
    for invalid in [
        json!({}),
        json!({"allowed":true}),
        json!({"enabled":null}),
        json!({"userId":other.id,"enabled":true}),
        json!({"minPriority":0}),
        json!({"minPriority":6}),
        json!({"cooldownSeconds":3601}),
        json!({"cooldownSeconds":-1}),
        json!({"cooldownSeconds":0.1}),
    ] {
        assert_eq!(
            call(&app, "PUT", path, &player, Some(invalid)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let options = json!({"enabled":true,"backgroundOnly":false,"showPreview":true,"silent":false,
        "minPriority":2,"cooldownSeconds":8});
    let (status, result) = call(&app, "PUT", path, &player, Some(options)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["data"]["showPreview"], true);
    let (_, response) = call(
        &app,
        "PUT",
        path,
        &player,
        Some(json!({"promptDismissed":true})),
    )
    .await;
    let saved = &response["data"];
    assert_eq!(saved["promptDismissed"], true);
    assert_eq!(saved["enabled"], true);
    assert_eq!(saved["backgroundOnly"], false);
    assert_eq!(saved["silent"], false);
    assert_eq!(
        call(&app, "GET", path, &other, None).await.1["data"],
        defaults
    );
    let sql = db.client().await;
    sql.execute("UPDATE config_parameters SET current_value='false' WHERE parameter_key='notifications.browser_enabled'",&[]).await.unwrap();
    let app = router(&db);
    let (_, blocked) = call(&app, "GET", path, &player, None).await;
    for key in [
        "allowed",
        "enabled",
        "previewAllowed",
        "showPreview",
        "promptAllowed",
    ] {
        assert_eq!(blocked["data"][key], false, "{key}");
    }
    assert_eq!(
        call(
            &app,
            "PUT",
            path,
            &player,
            Some(json!({"enabled":true,"silent":true}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    sql.execute(
        "UPDATE universes SET game_settings=jsonb_build_object(
        'notifications.browser_enabled','true','notifications.browser_preview_allowed','false',
        'notifications.browser_prompt_enabled','false','notifications.browser_min_priority','4',
        'notifications.browser_min_cooldown_seconds','60') WHERE id=1",
        &[],
    )
    .await
    .unwrap();
    let (_, limited) = call(&app, "GET", path, &player, None).await;
    assert_eq!(limited["data"]["enabled"], true);
    assert_eq!(limited["data"]["showPreview"], false);
    assert_eq!(limited["data"]["promptAllowed"], false);
    assert_eq!(limited["data"]["priorityFloor"], 4);
    assert_eq!(limited["data"]["minPriority"], 4);
    assert_eq!(limited["data"]["minCooldownSeconds"], 60);
    assert_eq!(limited["data"]["cooldownSeconds"], 60);
    sql.execute("UPDATE universes SET game_settings=jsonb_build_object('notifications.browser_enabled','true') WHERE id=1",&[]).await.unwrap();
    assert_eq!(
        &call(&app, "GET", path, &player, None).await.1["data"],
        saved
    );
    assert_eq!(
        call(&app, "PUT", channel, &player, Some(json!({"sound":true})))
            .await
            .1["data"]["browser"],
        true
    );
}
