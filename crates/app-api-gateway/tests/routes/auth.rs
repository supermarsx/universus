use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn login_returns_503_when_account_repository_is_unavailable() {
    let app = build_router_with_dependencies(
        TEST_SERVICE_NAME,
        None,
        AccountRepository::unavailable("database offline"),
    );
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/auth/login")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "email": "commander@example.com",
                        "password": "Str0ng-Commander-Password"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response_json(response).await;
    assert_eq!(body["success"], false);
    assert_eq!(body["error"], "Account service is unavailable");
}

#[tokio::test]
async fn auth_register_login_me_and_protected_route_journey() {
    let app = build_router(TEST_SERVICE_NAME);
    let password = "Str0ng-Commander-Password";
    let register = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/register")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "username": "NewCommander",
                        "email": "  New.Commander@Example.COM ",
                        "password": password
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(register.status(), StatusCode::OK);
    let register_body = response_json(register).await;
    assert_eq!(register_body["data"]["user"]["id"], "dev-1");
    assert_eq!(
        register_body["data"]["user"]["email"],
        "new.commander@example.com"
    );

    let login = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/login")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "email": "NEW.COMMANDER@example.com",
                        "password": password
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let token = login.headers()[platform_auth::ACCESS_TOKEN_HEADER]
        .to_str()
        .unwrap()
        .to_string();
    let token = token.as_str();
    let login_body = response_json(login).await;
    assert!(!login_body.to_string().contains(token));
    assert!(login_body["data"]["sessionId"].is_string());
    let claims = platform_auth::validate_token(&platform_auth::AuthConfig::from_env(), token)
        .expect("login returns a signed platform JWT");
    assert_eq!(claims.sub, "dev-1");
    assert_eq!(claims.username, "NewCommander");
    assert_eq!(claims.email.as_deref(), Some("new.commander@example.com"));
    assert_eq!(claims.role, "player");

    let me = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/me")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me.status(), StatusCode::OK);
    let me_body = response_json(me).await;
    assert_eq!(me_body["data"]["id"], "dev-1");
    assert_eq!(me_body["data"]["username"], "NewCommander");

    let profile = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/account/profile")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(profile.status(), StatusCode::OK);
    let profile_body = response_json(profile).await;
    assert_eq!(profile_body["data"]["username"], "NewCommander");

    let protected = app
        .oneshot(
            Request::builder()
                .uri("/api/account/resources")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(protected.status(), StatusCode::SERVICE_UNAVAILABLE);
    let protected_body = response_json(protected).await;
    assert_eq!(
        protected_body["error"],
        "Gameplay repository is unavailable"
    );
}

#[tokio::test]
async fn auth_registration_enforces_case_insensitive_uniqueness() {
    let app = build_router(TEST_SERVICE_NAME);
    let registration = |username: &str, email: &str| {
        Request::builder()
            .uri("/api/auth/register")
            .method("POST")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "username": username,
                    "email": email,
                    "password": "Str0ng-Commander-Password"
                })
                .to_string(),
            ))
            .unwrap()
    };

    let first = app
        .clone()
        .oneshot(registration("Commander", "commander@example.com"))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);

    for request in [
        registration("Other", " COMMANDER@EXAMPLE.COM "),
        registration("COMMANDER", "other@example.com"),
    ] {
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = response_json(response).await;
        assert_eq!(body["error"], "Username or email is already registered");
    }
}

#[tokio::test]
async fn auth_wrong_and_unknown_credentials_share_the_same_401() {
    let app = build_router(TEST_SERVICE_NAME);
    let register = Request::builder()
        .uri("/api/auth/register")
        .method("POST")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({
                "username": "Commander",
                "email": "commander@example.com",
                "password": "Str0ng-Commander-Password"
            })
            .to_string(),
        ))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(register).await.unwrap().status(),
        StatusCode::OK
    );

    for (email, password) in [
        ("commander@example.com", "Wr0ng-Password"),
        ("unknown@example.com", "Wr0ng-Password"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/auth/login")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"email": email, "password": password}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body = response_json(response).await;
        assert_eq!(body["error"], "Invalid email or password");
    }
}

#[tokio::test]
async fn auth_registration_rejects_malformed_and_weak_input() {
    let app = build_router(TEST_SERVICE_NAME);
    for payload in [
        json!({"username":"x", "email":"valid@example.com", "password":"Str0ngPassword"}),
        json!({"username":"ValidUser", "email":"not-an-email", "password":"Str0ngPassword"}),
        json!({"username":"ValidUser", "email":"valid@example.com", "password":"alllowercase"}),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/auth/register")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    let malformed = app
        .oneshot(
            Request::builder()
                .uri("/api/auth/register")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from("{"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn auth_logout_rejects_forged_token_and_reports_stateless_semantics() {
    let app = build_router(TEST_SERVICE_NAME);
    let forged = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/logout")
                .method("POST")
                .header("authorization", "Bearer forged-token")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);

    let valid = app
        .oneshot(
            Request::builder()
                .uri("/api/auth/logout")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(valid.status(), StatusCode::OK);
    let body = response_json(valid).await;
    assert_eq!(body["data"]["revoked"], false);
    assert_eq!(body["data"]["sessionRevocationSupported"], false);
}
