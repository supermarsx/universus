//! A return URL or a donation cannot confer access.
#[path = "support/signed_in.rs"]
mod signed_in;

use platform_testkit::TestDatabase;
use serde_json::json;
use signed_in::{call, router, sign_in};

#[tokio::test]
async fn funding_checkout_currency_and_membership_are_enforced() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "Player", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let client = db.client().await;
    client
        .execute(
            "UPDATE users SET country_code='GB' WHERE id=$1",
            &[&player.id],
        )
        .await
        .unwrap();
    let funding = "/api/funding";
    let choice = "/api/funding/currency";
    let (_, data) = call(&app, "GET", funding, &player, None).await;
    assert_eq!(data["data"]["currency"], "GBP", "{data}");
    assert_eq!(data["data"]["accessRequired"], false);
    assert_eq!(data["data"]["settings"]["donationEnabled"], false);
    for (code, status) in [(json!("XYZ"), 400), (json!("EUR"), 200), (json!(null), 200)] {
        assert_eq!(
            call(&app, "PUT", choice, &player, Some(json!({"currency":code})))
                .await
                .0,
            status
        );
        let (_, data) = call(&app, "GET", funding, &player, None).await;
        assert_eq!(
            data["data"]["currency"],
            if code == "EUR" { "EUR" } else { "GBP" }
        );
    }
    assert!(call(&app, "GET", funding, &other, None).await.1["data"]["currency"].is_null());
    let checkout = "/api/funding/checkout";
    let mut payload = json!({"kind":"membership","amountCents":500,"currency":"EUR","consent":true,"requestId":"c9bec5d0-fcd4-4465-bec8-0abf3501b378"});
    assert_eq!(
        call(&app, "POST", checkout, &player, Some(payload.clone()))
            .await
            .0,
        400
    );
    let dbs = db.database();
    dbs.set_setting("funding.membership_mode", "required", player.id, None)
        .await
        .unwrap();
    let (_, data) = call(&app, "GET", "/api/funding?result=success", &player, None).await;
    assert_eq!(data["data"]["accessRequired"], true);
    assert_eq!(
        call(&app, "GET", "/api/planets", &player, None).await.0,
        402
    );
    assert_eq!(
        call(&app, "GET", "/api/users/me", &player, None).await.0,
        200
    );
    for (key, bad) in [
        ("consent", json!(false)),
        ("amountCents", json!(1)),
        ("currency", json!("USD")),
    ] {
        let original = payload[key].take();
        payload[key] = bad;
        assert_eq!(
            call(&app, "POST", checkout, &player, Some(payload.clone()))
                .await
                .0,
            400
        );
        payload[key] = original;
    }
    dbs.set_setting("funding.membership_mode", "optional", player.id, None)
        .await
        .unwrap();
    assert_eq!(
        call(&app, "GET", "/api/planets", &player, None).await.0,
        200
    );
}
