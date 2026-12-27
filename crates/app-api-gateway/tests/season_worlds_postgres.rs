#[path = "support/signed_in.rs"]
mod signed_in;

use axum::{
    body::Body,
    http::{header, Request},
};
use hyper::body::to_bytes;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{router, sign_in};
use tower::ServiceExt;

async fn request(app: &axum::Router, token: &str, path: &str, body: Value) -> (u16, Value, String) {
    let req = Request::builder()
        .method(if body.is_null() { "GET" } else { "POST" })
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let access = res
        .headers()
        .get(platform_auth::ACCESS_TOKEN_HEADER)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = to_bytes(res.into_body()).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap(), access)
}

#[tokio::test]
async fn existing_login_creates_an_isolated_season_player_and_enters_only_its_own() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let primary = sign_in(&db, "Primary", "player").await;
    let stranger = sign_in(&db, "Stranger", "player").await;
    let sql = db.client().await;
    sql.batch_execute(
        "INSERT INTO universes (id,name,speed,registration_open) VALUES (2,'Seasonal',1,TRUE);
        INSERT INTO ladders (code,name,description,universe_id,start_time,end_time)
        VALUES ('solstice','Solstice','',2,now()-interval '1 hour',now()+interval '7 days');
        UPDATE universes SET season_id=(SELECT id FROM ladders WHERE code='solstice') WHERE id=2;",
    )
    .await
    .unwrap();
    let list = "/api/achievements/worlds";
    let enter = "/api/achievements/worlds/enter";
    let join = "/api/achievements/worlds/join";
    let (status, result, _) = request(&app, &primary.token, list, Value::Null).await;
    assert_eq!(status, 200, "{result}");
    let info = &result["data"];
    assert_eq!(info["transfersEnabled"], false);
    assert_eq!(info["worlds"][0]["canJoin"], true, "{result}");
    let world = json!({"universeId":2});
    let mut signup = json!({"universeId":2,"seasonId":info["worlds"][0]["season"]["id"],"username":"NightShift",
       "terms":{"termsVersion":info["terms"]["version"],"minimumAge":info["terms"]["minimumAge"],"acceptTerms":false,"confirmAge":true}});
    assert_ne!(
        request(&app, &primary.token, join, signup.clone()).await.0,
        200
    );
    signup["terms"]["acceptTerms"] = json!(true);
    let (status, result, _) = request(&app, &primary.token, join, signup.clone()).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(request(&app, &primary.token, join, signup).await.0, 409);
    assert_eq!(
        request(&app, &stranger.token, enter, world.clone()).await.0,
        409
    );
    let (_, joined, _) = request(&app, &primary.token, list, Value::Null).await;
    assert_eq!(joined["data"]["worlds"][0]["canEnter"], true, "{joined}");
    let (status, result, child) = request(&app, &primary.token, enter, world).await;
    assert_eq!(status, 200, "{result}");
    assert!(!child.is_empty());
    assert_eq!(
        request(&app, &primary.token, list, Value::Null).await.0,
        401
    );
    let (status, active, _) = request(&app, &child, list, Value::Null).await;
    assert_eq!(status, 200, "{active}");
    assert_eq!(active["data"]["isSeasonPlayer"], true);
    let (status, season, _) = request(&app, &child, "/api/season-pass", Value::Null).await;
    assert_eq!(status, 200, "{season}");
    assert!(season.to_string().contains("Solstice"));
    assert_ne!(
        request(&app, &child, enter, json!({"universeId":1}))
            .await
            .0,
        200
    );
    sql.execute(
        "UPDATE users SET is_banned=true WHERE id=$1",
        &[&primary.id],
    )
    .await
    .unwrap();
    assert_ne!(request(&app, &child, list, Value::Null).await.0, 200);
}
