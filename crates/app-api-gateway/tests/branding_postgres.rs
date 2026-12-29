#[path = "support/signed_in.rs"]
mod signed_in;

use axum::{body::Body, http::Request};
use platform_testkit::TestDatabase;
use tower::ServiceExt;

#[tokio::test]
async fn branding_exposes_only_valid_public_fields_and_gates_stored_scripts() {
    let db = TestDatabase::create().await;
    db.client().await.batch_execute(
        "UPDATE config_parameters SET current_value='Orchid' WHERE parameter_key='branding.name';
         UPDATE config_parameters SET current_value='void 0' WHERE parameter_key='branding.js';
         UPDATE config_parameters SET current_value='//third-party.invalid/logo.jpg' WHERE parameter_key='branding.logo';"
    ).await.unwrap();
    let request = Request::builder()
        .uri("/api/branding")
        .body(Body::empty())
        .unwrap();
    let response = signed_in::router(&db).oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let script = if platform_db::branding_js_allowed() {
        "void 0"
    } else {
        ""
    };
    assert_eq!(
        answer["data"],
        serde_json::json!({"blocks":[],"cache_seconds":20,"name":"Orchid","js":script,"logo":"","theme":"","css":"","accent":""})
    );
}
