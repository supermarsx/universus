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
async fn one_login_three_universes() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let pw = "A long password for my worlds 123!";
    let hash = platform_auth::hash_password(pw).unwrap();
    let primary = signed_in::sign_in_with_hash(&db, "Primary", "player", &hash).await;
    let stranger = sign_in(&db, "Stranger", "player").await;
    let sql = db.client().await;
    sql.batch_execute("INSERT INTO universes (id,name,speed,registration_open) VALUES (2,'Regular',1,TRUE),(3,'Other',1,TRUE),(4,'Locked',1,false);").await.unwrap();
    let list = "/api/lobby";
    let enter = "/api/lobby/enter";
    let join = "/api/lobby/join";
    let pref = "/api/lobby/preference";
    let login = "/api/auth/login";
    let credentials = json!({"email":"Primary@example.com","password":pw});
    let token = &primary.token;
    let (status, result, _) = request(&app, token, list, Value::Null).await;
    assert_eq!(status, 200, "{result}");
    let info = &result["data"];
    let terms = json!({"termsVersion":info["terms"]["version"],"minimumAge":info["terms"]["minimumAge"],"acceptTerms":true,"confirmAge":true});
    for (id, name, ok) in [
        (4, "LockedUser", false),
        (2, "FirstPlayer", true),
        (2, "Duplicate", false),
        (3, "SecondPlayer", true),
    ] {
        let (status, result, _) = request(
            &app,
            token,
            join,
            json!({"universeId":id,"seasonId":0,"username":name,"terms":terms}),
        )
        .await;
        assert_eq!(status == 200, ok, "{id} {status} {result}");
    }
    let world = json!({"universeId":2});
    for path in [enter, pref] {
        assert_ne!(
            request(&app, &stranger.token, path, world.clone()).await.0,
            200
        );
    }
    let (status, result, _) = request(&app, "", login, credentials.clone()).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["data"]["next"], "/lobby", "{result}");
    let (status, result, child) = request(&app, token, enter, world.clone()).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(request(&app, token, list, Value::Null).await.0, 401);
    let (status, result, _) = request(&app, &child, pref, world).await;
    assert_eq!(status, 200, "{result}");
    let (_, result, _) = request(&app, "", login, credentials).await;
    assert_eq!(result["data"]["next"], "/lobby?auto=1", "{result}");
    let (status, result, other) = request(&app, &child, enter, json!({"universeId":3})).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(request(&app, &child, list, Value::Null).await.0, 401);
    let (_, result, _) = request(&app, &other, list, Value::Null).await;
    assert_eq!(result["data"]["preferredUniverseId"], 2, "{result}");
    let (status, result, _) = request(&app, &other, pref, json!({"universeId":null})).await;
    assert_eq!(status, 200, "{result}");
    let (status, result, home) = request(&app, &other, enter, json!({"universeId":1})).await;
    assert_eq!(status, 200, "{result}");
    let (status, result, _) = request(&app, &home, list, Value::Null).await;
    assert_eq!(status, 200, "{result}");
    assert!(result["data"]["preferredUniverseId"].is_null());
}
