//! Chat routes on PostgreSQL. The rules are tested in
//! `platform-db/tests/chat_postgres.rs`; this is who gets which answer.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use platform_db::set_chat_mute;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tower::ServiceExt;

async fn ok(app: &Router, method: &str, uri: &str, actor: &Actor, body: Option<Value>) -> Value {
    let (status, body) = call(app, method, uri, actor, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}: {body}");
    body["data"].clone()
}

fn line(key: &str, text: &str) -> Option<Value> {
    Some(json!({ "commandId": key, "text": text }))
}

async fn verified(db: &TestDatabase, name: &str) -> Actor {
    // `sign_in` verifies the address, which chat asks for.
    sign_in(db, name, "player").await
}

#[tokio::test]
async fn staff_badge_in_chat_follows_the_channel_on_send_retry_and_read() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let staff = sign_in(&db, "Guide", "mod").await;
    let reader = verified(&db, "Reader").await;
    let preferences = "/api/themes/user/preferences";
    let channels = ok(&app, "GET", "/api/chat/channels", &staff, None).await;
    let lines = format!("/api/chat/channels/{}/lines", channels[0]["id"]);
    let command = line("hello", "Welcome");
    for (index, (place, style, expected)) in [
        ("global", "role", Some("mod")),
        ("global", "group", Some("moderator")),
        ("global", "staff", Some("staff")),
        ("help", "role", None),
    ]
    .into_iter()
    .enumerate()
    {
        ok(
            &app,
            "PUT",
            preferences,
            &staff,
            Some(json!({"showStaffBadge":true,"staffBadgePlaces":[place],"staffBadgeStyle":style})),
        )
        .await;
        let sent = ok(&app, "POST", &lines, &staff, command.clone()).await;
        assert_eq!(sent["alreadySent"], index != 0);
        let history = ok(&app, "GET", &lines, &reader, None).await;
        assert_eq!(sent["line"]["staffBadge"].as_str(), expected);
        assert_eq!(history["lines"][0]["staffBadge"].as_str(), expected);
    }
}

#[tokio::test]
async fn lines_are_sent_read_and_reported() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (anna, ben) = (verified(&db, "Anna").await, verified(&db, "Ben").await);
    let matches = ok(&app, "GET", "/api/chat/mentions?prefix=Be", &anna, None).await;
    assert_eq!(matches[0]["username"], "Ben");
    assert!(matches[0]["badges"].is_array());
    assert!(matches[0].get("email").is_none());
    let channels = ok(&app, "GET", "/api/chat/channels", &anna, None).await;
    let kinds = channels
        .as_array()
        .unwrap()
        .iter()
        .map(|channel| channel["kind"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(kinds, ["global", "trade", "help"]);
    assert_eq!(
        channels[0],
        json!({
            "id": channels[0]["id"], "kind": "global", "maxLength": 500,
            "secondsBetweenLines": 3, "mute": null
        })
    );
    let lines = format!("/api/chat/channels/{}/lines", channels[0]["id"]);

    let sent = ok(
        &app,
        "POST",
        &lines,
        &anna,
        line("k1", "<script>1</script>"),
    )
    .await;
    assert_eq!(sent["alreadySent"], false);
    let again = ok(
        &app,
        "POST",
        &lines,
        &anna,
        line("k1", "<script>1</script>"),
    )
    .await;
    assert_eq!(again["alreadySent"], true);
    assert_eq!(again["line"], sent["line"]);
    let (status, _) = call(&app, "POST", &lines, &anna, line("k1", "other")).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The pause of the channel.
    let hurried = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&lines)
                .header(header::AUTHORIZATION, format!("Bearer {}", anna.token))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(line("k2", "too soon").unwrap().to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(hurried.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait = hurried.headers()[header::RETRY_AFTER].to_str().unwrap();
    assert!((1..=3).contains(&wait.parse::<i64>().unwrap()));

    let history = ok(&app, "GET", &lines, &ben, None).await;
    assert_eq!(history["hasMore"], false);
    assert_eq!(history["lines"], json!([sent["line"]]));
    assert_eq!(history["lines"][0]["text"], "<script>1</script>");
    assert_eq!(history["lines"][0]["author"], "Anna");
    let id = sent["line"]["id"].as_i64().unwrap();
    let after = ok(&app, "GET", &format!("{lines}?after={id}"), &ben, None).await;
    assert_eq!(after["lines"], json!([]));

    let report = format!("/api/chat/lines/{id}/report");
    let answer = ok(
        &app,
        "POST",
        &report,
        &ben,
        Some(json!({ "reason": "insult" })),
    )
    .await;
    assert_eq!(answer, json!({ "reported": true }));

    for (method, uri, body, expected) in [
        (
            "GET",
            format!("{lines}?before=1&after=1"),
            None,
            StatusCode::BAD_REQUEST,
        ),
        (
            "GET",
            "/api/chat/channels/999/lines".to_string(),
            None,
            StatusCode::NOT_FOUND,
        ),
        (
            "GET",
            "/api/chat/channels/x/lines".to_string(),
            None,
            StatusCode::NOT_FOUND,
        ),
        (
            "POST",
            lines.clone(),
            line("k3", "a\nb"),
            StatusCode::BAD_REQUEST,
        ),
        (
            "POST",
            report,
            Some(json!({ "reason": "x" })),
            StatusCode::BAD_REQUEST,
        ),
        (
            "POST",
            "/api/chat/lines/999/report".to_string(),
            Some(json!({ "reason": "spam" })),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let (status, _) = call(&app, method, &uri, &ben, body).await;
        assert_eq!(status, expected, "{method} {uri}");
    }
}

#[tokio::test]
async fn those_who_may_not_write_learn_why() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (anna, new) = (
        verified(&db, "Anna").await,
        sign_in(&db, "New", "player").await,
    );
    let unverified = "UPDATE users SET email_verified = FALSE WHERE id = $1";
    db.client()
        .await
        .execute(unverified, &[&new.id])
        .await
        .unwrap();
    let channels = ok(&app, "GET", "/api/chat/channels", &anna, None).await;
    let lines = format!("/api/chat/channels/{}/lines", channels[0]["id"]);

    ok(&app, "GET", &lines, &new, None).await;
    let (status, body) = call(&app, "POST", &lines, &new, line("k", "hi")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "email_unverified");

    let mut staff = db.client().await;
    let transaction = staff.transaction().await.unwrap();
    set_chat_mute(
        &transaction,
        anna.id,
        None,
        "spam",
        None,
        Some(4_102_444_800),
    )
    .await
    .unwrap();
    transaction.commit().await.unwrap();
    let (status, body) = call(&app, "POST", &lines, &anna, line("k", "hi")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "muted");
    let mute = json!({ "reason": "spam", "until": 4_102_444_800_i64 });
    assert_eq!(body["mute"], mute);
    let channels = ok(&app, "GET", "/api/chat/channels", &anna, None).await;
    assert_eq!(channels[0]["mute"], mute);

    // A failing database is no empty chat.
    staff
        .batch_execute("ALTER TABLE chat_messages RENAME TO away")
        .await
        .unwrap();
    let (status, body) = call(&app, "GET", &lines, &anna, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.get("data").is_none());
}

#[tokio::test]
async fn account_age_limits_chat_sends_but_not_reading_or_retrying() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = verified(&db, "Anna").await;
    let channels = ok(&app, "GET", "/api/chat/channels", &anna, None).await;
    let lines = |index: usize| format!("/api/chat/channels/{}/lines", channels[index]["id"]);
    let sql = db.client().await;
    ok(&app, "POST", &lines(0), &anna, line("before", "Hello")).await;
    sql.execute("UPDATE config_parameters SET current_value='2' WHERE parameter_key='access.chat_min_age_hours'",&[]).await.unwrap();
    let replay = ok(&app, "POST", &lines(0), &anna, line("before", "Hello")).await;
    assert_eq!(replay["alreadySent"], true);
    for index in 0..3 {
        ok(&app, "GET", &lines(index), &anna, None).await;
        let (status, answer) = call(
            &app,
            "POST",
            &lines(index),
            &anna,
            line("later", "Hello again"),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert_eq!(answer["code"], "chat_account_age");
        assert!((1..=7200).contains(&answer["retryAfterSeconds"].as_i64().unwrap()));
    }
    sql.execute(
        "UPDATE users SET created_at=now()-INTERVAL '2 hours' WHERE id=$1",
        &[&anna.id],
    )
    .await
    .unwrap();
    ok(&app, "POST", &lines(1), &anna, line("later", "Hello again")).await;
}

#[tokio::test]
async fn replies_and_reactions_are_scoped_and_live_without_quoting_text_or_exposing_reactors() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (anna, ben) = (verified(&db, "Anna").await, verified(&db, "Ben").await);
    let channels = ok(&app, "GET", "/api/chat/channels", &anna, None).await;
    db.client()
        .await
        .execute("UPDATE chat_channels SET rate_limit_seconds = 0", &[])
        .await
        .unwrap();
    let global = &channels[0]["id"];
    let lines = format!("/api/chat/channels/{global}/lines");
    let first = ok(&app, "POST", &lines, &anna, line("first", "first line")).await;
    let id = first["line"]["id"].as_i64().unwrap();
    assert_eq!(first["line"].get("avatar"), Some(&Value::Null));
    db.client()
        .await
        .execute(
            "INSERT INTO player_cosmetics(user_id,cosmetic_code,kind,source,worn)
         VALUES ($1,'catpilot-avatar','avatar','matrix',TRUE)",
            &[&ben.id],
        )
        .await
        .unwrap();
    let database = db.database();
    let cursor = database.live_cursor().await.unwrap();
    let reply = Some(
        json!({"commandId":"reply","text":"here","replyToId":id,"staffBadge":"admin","avatar":"fake-avatar"}),
    );
    let answer = ok(&app, "POST", &lines, &ben, reply.clone()).await;
    assert_eq!(answer["line"]["replyToId"], id);
    assert_eq!(answer["line"]["avatar"], "catpilot-avatar");
    assert!(answer["line"]["staffBadge"].is_null());
    assert!(!answer.to_string().contains("first line"));
    let replay = ok(&app, "POST", &lines, &ben, reply).await;
    assert_eq!(replay["alreadySent"], true);
    assert_eq!(replay["line"]["avatar"], "catpilot-avatar");
    assert_eq!(
        call(&app, "POST", &lines, &ben, line("reply", "here"))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let endpoint = format!("/api/chat/lines/{id}/reactions");
    let react = |active: bool| Some(json!({"reaction":"clap","active":active}));
    for _ in 0..2 {
        let added = ok(&app, "POST", &endpoint, &ben, react(true)).await;
        assert_eq!(
            added,
            json!({"channelId":global,"lineId":id,"reactions":{"clap":1},"myReactions":["clap"]})
        );
    }
    let (events, _) = database.read_live_events(&cursor).await.unwrap();
    assert!(events.iter().any(|e|matches!(&e.content,platform_db::LiveContent::ChatLine(line) if line.reply_to_id==Some(id as i32) && line.avatar.as_deref()==Some("catpilot-avatar"))));
    let changes = events
        .iter()
        .filter(|e| e.event_type == "chat.reactions")
        .collect::<Vec<_>>();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].content,
        platform_db::LiveContent::Hint(json!({"channelId":global,"lineId":id}))
    );
    let public = ok(&app, "GET", &endpoint, &anna, None).await;
    assert_eq!(public["reactions"], json!({"clap":1}));
    assert_eq!(public["myReactions"], json!([]));
    let history = ok(&app, "GET", &lines, &ben, None).await;
    assert_eq!(history["lines"][0]["myReactions"], json!(["clap"]));
    assert_eq!(history["lines"][1]["avatar"], "catpilot-avatar");
    db.client()
        .await
        .execute(
            "UPDATE player_cosmetics SET worn = FALSE WHERE user_id=$1",
            &[&ben.id],
        )
        .await
        .unwrap();
    let later = ok(&app, "GET", &lines, &anna, None).await;
    assert_eq!(later["lines"][1].get("avatar"), Some(&Value::Null));
    assert_eq!(history["lines"][1]["replyToId"], id);
    assert_eq!(
        ok(&app, "POST", &endpoint, &ben, react(false)).await["reactions"],
        json!({})
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &endpoint,
            &ben,
            Some(json!({"reaction":"other","active":true}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let trade = format!("/api/chat/channels/{}/lines", channels[1]["id"]);
    let other = ok(&app, "POST", &trade, &anna, line("trade", "trade line")).await;
    let path = format!("/api/chat/lines/{}/reactions", other["line"]["id"]);
    assert_eq!(
        call(&app, "POST", &path, &ben, react(true)).await.0,
        StatusCode::NOT_FOUND
    );
    db.client()
        .await
        .execute(
            "UPDATE chat_messages SET is_deleted=TRUE WHERE id=$1::BIGINT",
            &[&id],
        )
        .await
        .unwrap();
    assert_eq!(
        call(&app, "GET", &endpoint, &ben, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &lines,
            &anna,
            Some(json!({"commandId":"after","text":"hello","replyToId":id}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn chat_edits_and_deletes_use_the_original_send_time() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = verified(&db, "Anna").await;
    let ben = verified(&db, "Ben").await;
    let channels = ok(&app, "GET", "/api/chat/channels", &anna, None).await;
    let path = format!("/api/chat/channels/{}/lines", channels[0]["id"]);
    let sent = ok(&app, "POST", &path, &anna, line("key", "original")).await;
    let id = sent["line"]["id"].as_i64().unwrap();
    let edit = format!("/api/chat/lines/{id}/edit");
    let delete = format!("/api/chat/lines/{id}/delete");
    let body = || Some(json!({"text":"edited"}));
    assert_eq!(
        call(&app, "POST", &edit, &ben, body()).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "POST", &delete, &ben, Some(json!({}))).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &edit,
            &anna,
            Some(json!({"text":"edited","sentAt":0}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let sql = db.client().await;
    sql.execute(
        "UPDATE chat_messages SET sent_at=now()-INTERVAL '6 minutes' WHERE id=$1::BIGINT",
        &[&id],
    )
    .await
    .unwrap();
    let answer = ok(&app, "POST", &edit, &anna, body()).await;
    assert_eq!(answer["lineId"], id);
    assert_eq!(answer["text"], "edited");
    assert!(answer["editedAt"].as_str().unwrap().ends_with('Z'));
    let history = ok(&app, "GET", &path, &ben, None).await;
    assert_eq!(history["lines"][0]["editedAt"], answer["editedAt"]);
    assert!(history["lines"][0].get("editHistory").is_none());
    let (status, error) = call(&app, "POST", &delete, &anna, Some(json!({}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error["code"], "chat_delete_expired");
    sql.execute(
        "UPDATE chat_messages SET sent_at=now()-INTERVAL '31 minutes' WHERE id=$1::BIGINT",
        &[&id],
    )
    .await
    .unwrap();
    let (status, error) = call(&app, "POST", &edit, &anna, body()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error["code"], "chat_edit_expired");
    let fresh = ok(&app, "POST", &path, &ben, line("key2", "withdraw")).await;
    let delete = format!("/api/chat/lines/{}/delete", fresh["line"]["id"]);
    let removed = ok(&app, "POST", &delete, &ben, Some(json!({}))).await;
    assert_eq!(removed["lineId"], fresh["line"]["id"]);
    let history = ok(&app, "GET", &path, &anna, None).await;
    assert_eq!(history["lines"].as_array().unwrap().len(), 1);
}
