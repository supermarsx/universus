//! Both accounts must independently confirm a review. No account or fleet moves.
#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use platform_testkit::TestDatabase;
use serde_json::json;
use signed_in::{call, router, sign_in};
const PATH: &str = "/api/support/handovers";

#[tokio::test]
async fn both_players_must_consent_and_either_can_withdraw() {
    let site = TestDatabase::create().await;
    let app = router(&site);
    let owner = sign_in(&site, "Donor", "player").await;
    let recipient = sign_in(&site, "Starter", "player").await;
    let outsider = sign_in(&site, "Stranger", "player").await;
    let staff = sign_in(&site, "Boss", "superadmin").await;
    let sql = site.client().await;
    let offer = || Some(json!({"action":"offer","player":"Starter"}));
    assert_eq!(
        call(&app, "POST", PATH, &owner, offer()).await.0,
        StatusCode::CONFLICT
    );
    sql.execute("UPDATE universes SET game_settings=game_settings||jsonb_build_object('fair_play.handover_enabled','true') WHERE id=1",&[]).await.unwrap();
    assert_eq!(
        call(&app, "POST", PATH, &staff, offer()).await.0,
        StatusCode::CONFLICT
    );
    let (status, result) = call(&app, "POST", PATH, &owner, offer()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let id = result["data"]["id"].as_i64().unwrap();
    let accept = || Some(json!({"action":"accept","id":id}));
    let revoke = || Some(json!({"action":"revoke","id":id}));
    assert_eq!(
        call(&app, "GET", PATH, &outsider, None).await.1["data"]["requests"],
        json!([])
    );
    assert_eq!(
        call(&app, "GET", PATH, &recipient, None).await.1["data"]["requests"][0]["player"],
        "Donor"
    );
    for actor in [&outsider, &owner] {
        assert_eq!(
            call(&app, "POST", PATH, actor, accept()).await.0,
            StatusCode::CONFLICT
        );
    }
    sql.execute(
        "UPDATE users SET created_at=now()-INTERVAL '8 days' WHERE id=$1",
        &[&recipient.id],
    )
    .await
    .unwrap();
    assert_eq!(
        call(&app, "POST", PATH, &recipient, accept()).await.0,
        StatusCode::CONFLICT
    );
    sql.execute(
        "UPDATE users SET created_at=now() WHERE id=$1",
        &[&recipient.id],
    )
    .await
    .unwrap();
    assert!(site
        .database()
        .staff_support_cases(1, None, None)
        .await
        .unwrap()
        .is_empty());
    let (status, result) = call(&app, "POST", PATH, &recipient, accept()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        call(&app, "POST", PATH, &recipient, accept()).await.0,
        StatusCode::CONFLICT
    );
    let staff_cases = site
        .database()
        .staff_support_cases(1, None, None)
        .await
        .unwrap();
    assert_eq!(staff_cases.len(), 1);
    let consent = &staff_cases[0]["handover"];
    assert_eq!(consent["valid"], true);
    assert_eq!(consent["recipientId"], recipient.id);
    assert_eq!(consent["ownerId"], owner.id);
    assert_eq!(
        call(&app, "POST", PATH, &outsider, revoke()).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&app, "POST", PATH, &owner, revoke()).await.0,
        StatusCode::OK
    );
    let evidence = site
        .database()
        .staff_support_cases(1, None, None)
        .await
        .unwrap();
    assert_eq!(evidence[0]["handover"]["valid"], false);
    assert_eq!(evidence[0]["handover"]["revokedBy"], owner.id);
    assert_eq!(
        call(&app, "GET", PATH, &recipient, None).await.1["data"]["requests"][0]["revoked"],
        true
    );
    assert_eq!(
        call(&app, "POST", PATH, &owner, offer()).await.0,
        StatusCode::CONFLICT
    );
    sql.execute(
        "UPDATE auth_sessions SET authenticated_at=now()-INTERVAL '1 hour'",
        &[],
    )
    .await
    .unwrap();
    assert_eq!(
        call(&app, "POST", PATH, &owner, offer()).await.0,
        StatusCode::FORBIDDEN
    );
}
