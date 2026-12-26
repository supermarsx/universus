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
async fn lines_are_sent_read_and_reported() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (anna, ben) = (verified(&db, "Anna").await, verified(&db, "Ben").await);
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
