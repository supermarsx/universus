//! The real scheduler program warns players before the time to verify their
//! address runs out (IDN-005), and the gateway tells the site the date.

mod support;

use platform_testkit::TestDatabase;
use serde_json::Value;
use support::{finish_phase, serve_gateway, Player};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_scheduler_warns_and_the_site_knows_the_date() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let player = Player::register(&base, &client, "Settler").await;
    let conditions = player.data("/api/auth/conditions").await;
    assert_eq!(conditions["verificationDueAtUnix"], Value::Null);
    for change in [
        "email_verified = FALSE",
        "verification_due_at = to_timestamp(EXTRACT(EPOCH FROM now())::BIGINT + 90000)",
    ] {
        client
            .execute(&format!("UPDATE users SET {change}"), &[])
            .await
            .unwrap();
    }
    let due: i64 = client
        .query_one(
            "SELECT EXTRACT(EPOCH FROM verification_due_at)::BIGINT FROM users WHERE id = $1",
            &[&player.id],
        )
        .await
        .unwrap()
        .get(0);
    let conditions = player.data("/api/auth/conditions").await;
    assert_eq!(conditions["verificationDueAtUnix"], due);
    assert_eq!(conditions["verificationRequired"], false);

    finish_phase(&db, &client).await;
    assert_eq!(player.notice_types().await, ["verification_reminder"]);
    let mails: i64 = client
        .query_one(
            "SELECT COUNT(*) FROM communication_outbox
             WHERE template_key = 'verification_reminder' AND state = 'pending'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(mails, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduled_vacation_starts_and_returns_without_a_player_request() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let player = Player::register(&base, &client, "Traveler").await;
    let now: i64 = client
        .query_one("SELECT EXTRACT(EPOCH FROM now())::BIGINT", &[])
        .await
        .unwrap()
        .get(0);
    let (status, body) = player
        .send(
            reqwest::Method::PUT,
            "/api/account/vacation/schedule",
            &serde_json::json!({"startAt": now + 3600, "endAt": now + 259200}),
        )
        .await;
    assert!(status.is_success(), "{body}");
    client
        .execute(
            "UPDATE users SET vacation_scheduled_start_at = now() - INTERVAL '1 second' WHERE id = $1",
            &[&player.id],
        )
        .await
        .unwrap();
    finish_phase(&db, &client).await;
    let active: bool = client
        .query_one(
            "SELECT vacation_mode FROM users WHERE id = $1",
            &[&player.id],
        )
        .await
        .unwrap()
        .get(0);
    assert!(active);
    client
        .execute(
            "UPDATE users SET vacation_started_at = now() - INTERVAL '49 hours',
             vacation_scheduled_end_at = now() - INTERVAL '1 second' WHERE id = $1",
            &[&player.id],
        )
        .await
        .unwrap();
    finish_phase(&db, &client).await;
    let returned: bool = client
        .query_one(
            "SELECT NOT vacation_mode AND vacation_scheduled_end_at IS NULL
             AND vacation_scheduled_start_at IS NULL FROM users WHERE id = $1",
            &[&player.id],
        )
        .await
        .unwrap()
        .get(0);
    assert!(returned);
}
