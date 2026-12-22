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
