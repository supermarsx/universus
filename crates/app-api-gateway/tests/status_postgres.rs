//! The public list of incidents (ACT-026).

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::router;
use tower::ServiceExt;

const HOSTILE: &str = "<img src=x onerror=\"document.title='owned'\">{{shell.login}}";

async fn status(app: &axum::Router) -> (StatusCode, Value) {
    let request = Request::get("/api/status").body(Body::empty()).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn act_026_everybody_reads_title_text_state_and_times_and_nothing_else() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .execute(
            "INSERT INTO status_incidents (title, description, status, severity,
                    affected_components, start_time, end_time, created_by, created_by_username)
             VALUES ($1, $1, 'investigating', 'critical', '[\"secret-part\"]',
                     to_timestamp(1000), NULL, 4711, 'SecretStaffName'),
                    ('Over', NULL, 'resolved', 'low', '[]',
                     now() - INTERVAL '40 days', now() - INTERVAL '29 days', 4711, 'SecretStaffName'),
                    ('Long over', 'x', 'resolved', 'low', '[]',
                     now() - INTERVAL '40 days', now() - INTERVAL '31 days', 4711, 'SecretStaffName')",
            &[&HOSTILE],
        )
        .await
        .unwrap();
    let app = router(&db);
    let (code, answer) = status(&app).await;
    assert_eq!(code, StatusCode::OK, "{answer}");
    let incidents = answer["data"]["incidents"].as_array().unwrap();
    // Open ones first. What an old one leaves behind is not shown.
    assert_eq!(incidents.len(), 2, "{answer}");
    assert_eq!(
        incidents[0],
        json!({"title": HOSTILE, "text": HOSTILE, "state": "investigating",
               "startedAtUnix": 1000, "endedAtUnix": null})
    );
    assert_eq!(incidents[1]["title"], "Over");
    assert_eq!(incidents[1]["text"], "");
    assert!(incidents[1]["endedAtUnix"].is_i64());
    let fields: Vec<_> = incidents[1].as_object().unwrap().keys().collect();
    assert_eq!(fields.len(), 5, "{fields:?}");
    for kept_back in ["secret-part", "SecretStaffName", "4711", "critical"] {
        assert!(!answer.to_string().contains(kept_back), "{kept_back}");
    }

    // A second look within seconds is not another question to the database.
    client
        .batch_execute("DELETE FROM status_incidents")
        .await
        .unwrap();
    assert_eq!(status(&app).await, (StatusCode::OK, answer));
    // Another gateway has nothing kept.
    let (_, fresh) = status(&router(&db)).await;
    assert_eq!(fresh["data"], json!({"incidents": []}));
}

/// Not an empty list: that would say that all is well.
#[tokio::test(flavor = "multi_thread")]
async fn act_026_a_database_error_is_no_empty_list() {
    let db = TestDatabase::create().await;
    db.client()
        .await
        .batch_execute("ALTER TABLE status_incidents RENAME TO status_incidents_away")
        .await
        .unwrap();
    let app = router(&db);
    let (code, answer) = status(&app).await;
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
    // And the error is not kept.
    db.client()
        .await
        .batch_execute("ALTER TABLE status_incidents_away RENAME TO status_incidents")
        .await
        .unwrap();
    assert_eq!(status(&app).await.0, StatusCode::OK);
}
