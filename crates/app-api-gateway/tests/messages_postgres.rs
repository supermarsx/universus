//! Message and block routes on PostgreSQL. The rules are tested in
//! `platform-db/tests/messaging_postgres.rs`; this is who gets which answer.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tower::ServiceExt;

const SEND: &str = "/api/messages/send";

async fn ok(app: &Router, method: &str, uri: &str, actor: &Actor, body: Option<Value>) -> Value {
    let (status, body) = call(app, method, uri, actor, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}: {body}");
    assert_eq!(body["success"], true);
    body["data"].clone()
}

async fn refused(
    app: &Router,
    method: &str,
    uri: &str,
    actor: &Actor,
    body: Option<Value>,
) -> (StatusCode, String) {
    let (status, body) = call(app, method, uri, actor, body).await;
    assert_eq!(body["success"], false, "{method} {uri}");
    assert!(body.get("data").is_none());
    (status, body["error"].as_str().unwrap().to_string())
}

fn letter(key: &str, to: &str) -> Option<Value> {
    Some(
        json!({ "commandId": key, "to": to, "subject": "<b>Hi</b>", "body": "<script>1</script>" }),
    )
}

#[tokio::test]
async fn dm_badge_follows_the_sender_current_role_and_message_opt_in() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "superadmin").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let sent = ok(&app, "POST", SEND, &anna, letter("k1", "Ben")).await;
    let path = format!("/api/messages/{}", sent["messageId"]);
    let opened = ok(&app, "GET", &path, &ben, None).await;
    assert!(opened.get("staffBadge").is_none());
    let client = db.client().await;
    client.execute(
        "INSERT INTO theme_preferences (user_id, show_staff_badge, staff_badge_places)
         VALUES ($1, TRUE, ARRAY['messages']::text[])
         ON CONFLICT (user_id) DO UPDATE SET show_staff_badge=TRUE, staff_badge_places=EXCLUDED.staff_badge_places",
        &[&anna.id],
    ).await.unwrap();
    assert_eq!(
        ok(&app, "GET", &path, &ben, None).await["staffBadge"],
        "superadmin"
    );
    let inbox = ok(&app, "GET", "/api/messages", &ben, None).await;
    assert_eq!(inbox[0]["staffBadge"], "superadmin");
    let outbox = ok(&app, "GET", "/api/messages?box=outbox", &anna, None).await;
    assert_eq!(outbox[0]["staffBadge"], "superadmin");
    for (style, badge) in [
        ("group", "admin"),
        ("staff", "staff"),
        ("role", "superadmin"),
    ] {
        ok(
            &app,
            "PUT",
            "/api/themes/user/preferences",
            &anna,
            Some(json!({"staffBadgeStyle":style})),
        )
        .await;
        assert_eq!(
            ok(&app, "GET", &path, &ben, None).await["staffBadge"],
            badge
        );
    }
    let mut forgery = letter("k2", "Anna").unwrap();
    forgery["staffBadge"] = json!("admin");
    ok(&app, "POST", SEND, &ben, Some(forgery)).await;
    let inbox = ok(&app, "GET", "/api/messages", &anna, None).await;
    assert!(inbox[0].get("staffBadge").is_none());
    client
        .execute(
            "UPDATE theme_preferences SET staff_badge_places=ARRAY['global'] WHERE user_id=$1",
            &[&anna.id],
        )
        .await
        .unwrap();
    assert!(ok(&app, "GET", &path, &ben, None)
        .await
        .get("staffBadge")
        .is_none());
}

#[tokio::test]
async fn sender_only_edits_and_retractions_expire_from_original_send_time() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let sent = ok(&app, "POST", SEND, &anna, letter("k1", "Ben")).await;
    let id = sent["messageId"].as_i64().unwrap() as i32;
    let path = format!("/api/messages/{id}");
    let edit = format!("{path}/edit");
    let retract = format!("{path}/delete");
    let change = Some(json!({"subject":"Correction","body":"Corrected text"}));
    let empty = Some(json!({}));
    for (uri, body) in [(&edit, change.clone()), (&retract, empty.clone())] {
        assert_eq!(
            refused(&app, "POST", uri, &ben, body).await.0,
            StatusCode::NOT_FOUND
        );
    }
    let initial = ok(&app, "GET", &path, &ben, None).await;
    let saved = ok(&app, "POST", &edit, &anna, change.clone()).await;
    let row = ok(&app, "GET", &path, &ben, None).await;
    assert_eq!(row["subject"], "Correction");
    assert_eq!(row["body"], "Corrected text");
    assert_eq!(row["sentAt"], initial["sentAt"]);
    assert!(saved["editedAt"].is_string());
    assert_eq!(row["editedAt"], saved["editedAt"]);
    let list = ok(&app, "GET", "/api/messages", &ben, None).await;
    assert_eq!(list[0]["editedAt"], saved["editedAt"]);
    assert_eq!(list[0]["unread"], false);
    let client = db.client().await;
    client
        .execute(
            "UPDATE messages SET sent_at=now()-interval '6 minutes' WHERE id=$1",
            &[&id],
        )
        .await
        .unwrap();
    ok(&app, "POST", &edit, &anna, change.clone()).await;
    let (status, response) = call(&app, "POST", &retract, &anna, empty.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(response["code"], "message_delete_expired");
    client
        .execute(
            "UPDATE messages SET sent_at=now()-interval '31 minutes' WHERE id=$1",
            &[&id],
        )
        .await
        .unwrap();
    let (status, response) = call(&app, "POST", &edit, &anna, change).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(response["code"], "message_edit_expired");
    let sent = ok(&app, "POST", SEND, &anna, letter("k2", "Ben")).await;
    let path = format!("/api/messages/{}", sent["messageId"]);
    assert_eq!(
        ok(&app, "POST", &format!("{path}/delete"), &anna, empty).await["retracted"],
        true
    );
    for actor in [&anna, &ben] {
        assert_eq!(
            refused(&app, "GET", &path, actor, None).await.0,
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn a_message_goes_from_one_inbox_to_the_other() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let admin = sign_in(&db, "Boss", "superadmin").await;

    for actor in [&anna, &ben] {
        let empty = ok(&app, "GET", "/api/messages", actor, None).await;
        assert_eq!(empty, json!([]), "no invented messages");
    }
    let sent = ok(&app, "POST", SEND, &anna, letter("k1", "ben")).await;
    let again = ok(&app, "POST", SEND, &anna, letter("k1", "ben")).await;
    assert_eq!(sent["messageId"], again["messageId"]);
    assert_eq!(
        (&sent["alreadySent"], &again["alreadySent"]),
        (&json!(false), &json!(true))
    );

    let inbox = ok(&app, "GET", "/api/messages", &ben, None).await;
    assert_eq!(inbox.as_array().unwrap().len(), 1);
    let row = &inbox[0];
    assert_eq!(
        (&row["from"], &row["kind"]),
        (&json!("Anna"), &json!("player"))
    );
    assert_eq!(row["subject"], "<b>Hi</b>", "kept as written");
    assert_eq!(row["unread"], true);
    let outbox = ok(&app, "GET", "/api/messages?box=outbox", &anna, None).await;
    assert_eq!(outbox[0]["to"], "Ben");
    assert_eq!(outbox[0]["unread"], false);

    let one = format!("/api/messages/{}", row["id"]);
    // Being an administrator opens nobody's messages.
    let report = format!("{one}/report");
    for (method, uri, body) in [
        ("GET", &one, None),
        ("DELETE", &one, None),
        ("POST", &report, Some(json!({ "reason": "spam" }))),
    ] {
        let (status, _) = refused(&app, method, uri, &admin, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method}");
    }
    let count = "/api/messages/unread-count";
    let unread = ok(&app, "GET", count, &ben, None).await;
    assert_eq!(
        (&unread["unreadCount"], &unread["byKind"]["player"]),
        (&json!(1), &json!(1))
    );
    let opened = ok(&app, "GET", &one, &ben, None).await;
    assert_eq!(opened["body"], "<script>1</script>");
    assert_eq!(ok(&app, "GET", count, &ben, None).await["unreadCount"], 0);

    ok(
        &app,
        "POST",
        &report,
        &ben,
        Some(json!({ "reason": "insult", "note": "!" })),
    )
    .await;
    let (status, _) = refused(&app, "POST", &report, &ben, Some(json!({ "reason": "x" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let name = json!({ "kind": "player_name", "targetId": anna.id, "reason": "insult" });
    ok(&app, "POST", "/api/player-reports", &ben, Some(name)).await;

    ok(&app, "DELETE", &one, &ben, None).await;
    assert_eq!(
        ok(&app, "GET", "/api/messages", &ben, None).await,
        json!([])
    );
    assert_eq!(ok(&app, "GET", &one, &anna, None).await["to"], "Ben");
}

#[tokio::test]
async fn a_blocked_sender_cannot_tell_it_from_an_unknown_name() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let block = Some(json!({ "username": "anna", "reason": "rude" }));
    let made = ok(&app, "POST", "/api/player-blocks", &ben, block).await;
    assert_eq!(
        (&made["blockedUserId"], &made["scope"]),
        (&json!(anna.id), &json!("all"))
    );

    let blocked = refused(&app, "POST", SEND, &anna, letter("k1", "Ben")).await;
    let unknown = refused(&app, "POST", SEND, &anna, letter("k2", "Nobody")).await;
    assert_eq!(blocked, unknown);
    assert_eq!(blocked.0, StatusCode::NOT_FOUND);
    let (status, _) = refused(&app, "POST", SEND, &ben, letter("k1", "Anna")).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let blocks = ok(&app, "GET", "/api/player-blocks", &ben, None).await;
    assert_eq!(blocks[0]["username"], "Anna");
    assert_eq!(
        ok(&app, "GET", "/api/player-blocks", &anna, None).await,
        json!([])
    );
    for (body, expected) in [
        (json!({ "username": "Nobody" }), StatusCode::NOT_FOUND),
        (json!({ "blockedUserId": 999_999 }), StatusCode::NOT_FOUND),
        (json!({ "blockedUserId": ben.id }), StatusCode::BAD_REQUEST),
        (json!({}), StatusCode::BAD_REQUEST),
        (
            json!({ "username": "Anna", "scope": "x" }),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (status, _) =
            refused(&app, "POST", "/api/player-blocks", &ben, Some(body.clone())).await;
        assert_eq!(status, expected, "{body}");
    }
    let uri = format!("/api/player-blocks/{}", anna.id);
    ok(&app, "DELETE", &uri, &ben, None).await;
    let (status, _) = refused(&app, "DELETE", "/api/player-blocks/Anna", &ben, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    ok(&app, "POST", SEND, &anna, letter("k1", "Ben")).await;
}

#[tokio::test]
async fn refusals_have_the_right_status() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    sign_in(&db, "Ben", "player").await;
    let long = "x".repeat(5_001);
    for body in [
        json!({ "to": "Ben", "subject": "a", "body": "b" }),
        json!({ "commandId": "k", "to": "Ben", "subject": "", "body": "b" }),
        json!({ "commandId": "k", "to": "Ben", "subject": "a", "body": long }),
        json!({ "commandId": "k", "to": "Ben", "subject": "a", "body": "b\u{202E}c" }),
        json!({ "commandId": "k", "to": "Anna", "subject": "a", "body": "b" }),
    ] {
        let (status, _) = refused(&app, "POST", SEND, &anna, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    for uri in ["/api/messages?box=other", "/api/messages?kind=other"] {
        let (status, _) = refused(&app, "GET", uri, &anna, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    for number in 0..10 {
        ok(
            &app,
            "POST",
            SEND,
            &anna,
            letter(&format!("k{number}"), "Ben"),
        )
        .await;
    }
    let changed = Some(json!({ "commandId": "k0", "to": "Ben", "subject": "a", "body": "b" }));
    let (status, _) = refused(&app, "POST", SEND, &anna, changed).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let request = Request::builder()
        .method("POST")
        .uri(SEND)
        .header(header::AUTHORIZATION, format!("Bearer {}", anna.token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(letter("k10", "Ben").unwrap().to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait: i64 = response.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&wait));

    db.client()
        .await
        .batch_execute("ALTER TABLE messages RENAME TO messages_away")
        .await
        .unwrap();
    for (method, uri, body) in [
        ("GET", "/api/messages", None),
        ("POST", SEND, letter("k11", "Ben")),
    ] {
        let (status, error) = refused(&app, method, uri, &anna, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error, "Messages are unavailable");
    }
}

#[tokio::test]
async fn an_unverified_player_is_told_why_nothing_is_sent() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    sign_in(&db, "Ben", "player").await;
    db.client()
        .await
        .execute("UPDATE users SET email_verified = FALSE", &[])
        .await
        .unwrap();
    let (status, answer) = call(&app, "POST", SEND, &anna, letter("k1", "ben")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["code"], "email_unverified");
}

#[tokio::test]
async fn inbox_policy_and_chat_identity_are_checked_before_delivery() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    let prefs = "/api/themes/user/preferences";
    let missing = refused(&app, "POST", SEND, &anna, letter("a", "Nobody")).await;
    let mut guarded = letter("a", "Ben").unwrap();
    guarded["toUserId"] = json!(anna.id);
    assert_eq!(
        refused(&app, "POST", SEND, &anna, Some(guarded.clone())).await,
        missing
    );
    guarded["toUserId"] = json!(ben.id);
    for mode in ["nobody", "alliance"] {
        ok(&app, "PUT", prefs, &ben, Some(json!({"dmPrivacy":mode}))).await;
        assert_eq!(
            refused(&app, "POST", SEND, &anna, Some(guarded.clone())).await,
            missing
        );
        assert_eq!(
            refused(&app, "POST", SEND, &anna, letter("b", "Ben")).await,
            missing
        );
    }
    assert_eq!(
        ok(&app, "GET", "/api/messages", &ben, None).await,
        json!([])
    );
    db.client().await.batch_execute(&format!(
        "INSERT INTO alliances (id, name, tag, founder_id) VALUES (7, 'North', 'NRTH', {0});
         INSERT INTO alliance_members (alliance_id, user_id) VALUES (7, {0}), (7, {1}) ON CONFLICT DO NOTHING;",
        anna.id, ben.id
    )).await.unwrap();
    ok(&app, "POST", SEND, &anna, Some(guarded.clone())).await;
    guarded["toUserId"] = json!(anna.id);
    assert_eq!(
        refused(&app, "POST", SEND, &anna, Some(guarded)).await.0,
        StatusCode::CONFLICT
    );
    ok(
        &app,
        "PUT",
        prefs,
        &ben,
        Some(json!({"dmPrivacy":"nobody"})),
    )
    .await;
    assert_eq!(
        refused(&app, "POST", SEND, &anna, letter("b", "Ben")).await,
        missing
    );
    ok(
        &app,
        "PUT",
        prefs,
        &ben,
        Some(json!({"dmPrivacy":"everyone"})),
    )
    .await;
    ok(&app, "POST", SEND, &anna, letter("b", "Ben")).await;
}
