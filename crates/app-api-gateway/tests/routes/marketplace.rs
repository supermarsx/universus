use axum::http::StatusCode;
use serde_json::{json, Value};

use super::*;

fn listing(wanted_amount: Option<i64>) -> Value {
    let mut payload = json!({
        "planetId": 1,
        "listingType": "resource",
        "resourceType": "metal",
        "quantity": 100,
        "pricePerUnit": 2,
        "totalPrice": 200,
        "wantedType": "crystal"
    });
    if let Some(amount) = wanted_amount {
        payload["wantedAmount"] = json!(amount);
    }
    payload
}

#[tokio::test]
async fn marketplace_rejects_a_listing_without_wanted_amount_and_stays_usable() {
    let app = build_router(TEST_SERVICE_NAME);
    for wanted_amount in [None, Some(0), Some(-5)] {
        // A panicking handler must fail the assertion, not this task.
        let request = tokio::spawn(post_as_commander(
            app.clone(),
            "/api/marketplace/listings",
            listing(wanted_amount),
        ));
        let rejected = request.await.expect("handler must not panic");
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response_json(rejected).await["success"], false);
    }

    let accepted =
        post_as_commander(app.clone(), "/api/marketplace/listings", listing(Some(75))).await;
    assert_eq!(accepted.status(), StatusCode::OK);
    let body = response_json(accepted).await;
    assert_eq!(body["data"]["listing"]["wanted_amount"], 75);
}
