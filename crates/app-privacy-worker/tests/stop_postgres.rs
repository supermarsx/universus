//! The worker is told to stop while it prepares an export (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use platform_db::{PrivacyRequestCreateInput, PrivacyRequestType};
use platform_testkit::{Program, TestDatabase};
use tokio::time::sleep;

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_the_request_in_hand_is_carried_out() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let user_id: i32 = client
        .query_one(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Dora', 'dora@example.test', '!', 1) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    db.database()
        .create_privacy_request(PrivacyRequestCreateInput {
            universe_id: 1,
            user_id,
            request_type: PrivacyRequestType::Export,
            idempotency_key: "stopped-export".to_string(),
            request_source: "stop_postgres_test".to_string(),
            requester_ip_digest: None,
            encrypted_payload: None,
            erasure_cooling_off_seconds: None,
        })
        .await
        .unwrap();
    let held = db.hold("notifications").await;
    let (url, key) = (db.connection_url(), STANDARD.encode([8; 32]));
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-privacy-worker"),
        &[
            ("DATABASE_URL", &url),
            ("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64", &key),
            ("PRIVACY_WORKER_ID", "stopped"),
            ("PRIVACY_EXPORT_KEY_ID", "v1:stopped"),
            ("PRIVACY_EXPORT_KEY_BASE64", &key),
            ("PRIVACY_WORKER_HEALTH_ADDR", "127.0.0.1:0"),
            ("PRIVACY_WORKER_POLL_INTERVAL_MS", "200"),
        ],
    );
    held.somebody_waits().await;
    program.tell_to_stop();
    // More than other services may take: what was handed over is recorded.
    sleep(Duration::from_secs(12)).await;
    assert!(program.runs(), "it left its work");
    held.release().await;
    program.ends_within(Duration::from_secs(5)).await;
    let state: String = client
        .query_one("SELECT status FROM gdpr_requests", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(state, "completed");
}
