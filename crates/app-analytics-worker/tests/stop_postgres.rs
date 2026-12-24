//! The worker is told to stop while it stores events (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

#[path = "support/broker.rs"]
mod broker;

use std::time::Duration;

use broker::TestBroker;
use platform_db::{
    AnalyticsEvent, ConsentStatus, ConsentUpdate, ANALYTICS_CONSENT_PURPOSE, ANALYTICS_QUEUE_NAME,
};
use platform_testkit::{Program, TestDatabase};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_the_events_in_hand_are_stored_once() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let user_id: i32 = client
        .query_one(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Player', 'player@example.test', '!', 1) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    db.database()
        .set_privacy_consent(ConsentUpdate {
            universe_id: 1,
            user_id,
            purpose: ANALYTICS_CONSENT_PURPOSE.to_string(),
            channel: "all".to_string(),
            status: ConsentStatus::Granted,
            lawful_basis: "consent".to_string(),
            policy_version: "privacy-v1".to_string(),
            proof_digest: Some([7; 32]),
            expires_at_unix: None,
            changed_by_user_id: user_id,
            actor_type: "user".to_string(),
        })
        .await
        .unwrap();
    let broker = TestBroker::start().await;
    let events: Vec<_> = (0..4)
        .map(|_| {
            AnalyticsEvent::new(1, user_id, "session_start", None)
                .unwrap()
                .to_message()
        })
        .collect();
    broker.publish(ANALYTICS_QUEUE_NAME, &events).await;
    let held = db.hold("analytics_events").await;
    let (url, broker_url) = (db.connection_url(), broker.url());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-analytics-worker"),
        &[
            ("DATABASE_URL", &url),
            ("MESSAGE_BROKER_URL", &broker_url),
            ("ANALYTICS_BATCH_SIZE", "4"),
        ],
    );
    held.somebody_waits().await;
    program.tell_to_stop();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(program.runs(), "it left its work");
    held.release().await;
    program.ends_within(Duration::from_secs(4)).await;
    let stored: i64 = client
        .query_one("SELECT COUNT(*) FROM analytics_events", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(stored, 4);
    assert_eq!(broker.waiting(ANALYTICS_QUEUE_NAME).await, 0);
}
