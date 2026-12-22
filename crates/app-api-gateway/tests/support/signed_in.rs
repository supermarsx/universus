//! Accounts with a live session, and requests in their name.
#![allow(dead_code)]

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use hyper::body::to_bytes;
use platform_db::{AccountCreateInput, AuthSessionCreateInput};
use platform_testkit::TestDatabase;
use serde_json::Value;
use tower::ServiceExt;

#[derive(Clone)]
pub struct Actor {
    pub id: i32,
    pub token: String,
}

pub fn router(db: &TestDatabase) -> axum::Router {
    let database = db.database();
    build_router_with_dependencies(
        "app-api-gateway",
        Some(database.clone()),
        AccountRepository::from_environment(Some(database)),
    )
}

/// A player, or a member of staff with this role and an open admin session.
pub async fn sign_in(db: &TestDatabase, name: &str, role: &str) -> Actor {
    let no_password = "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA";
    sign_in_with_hash(db, name, role, no_password).await
}

/// For requests that must confirm the password.
pub async fn sign_in_with_hash(
    db: &TestDatabase,
    name: &str,
    role: &str,
    password_hash: &str,
) -> Actor {
    let database = db.database();
    let account = database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{name}@example.com"),
            password_hash: password_hash.to_string(),
        })
        .await
        .unwrap();
    let id: i32 = account.id.parse().unwrap();
    platform_testkit::verify_address(&db.client().await, id).await;
    if role != "player" {
        db.grant_staff_role(id, role).await;
    }
    let config = platform_auth::AuthConfig {
        jwt_secret: "default-secret".to_string(),
        jwt_expiry_seconds: 86_400,
        ..platform_auth::AuthConfig::default()
    };
    let refresh_token = platform_auth::generate_opaque_refresh_token();
    let issue = database
        .create_auth_session(AuthSessionCreateInput {
            account_id: account.id.clone(),
            session_id: platform_auth::generate_secure_id(),
            family_id: platform_auth::generate_secure_id(),
            refresh_token_digest: platform_auth::refresh_token_digest(&refresh_token).to_vec(),
            refresh_expiry_seconds: config.refresh_expiry_seconds,
            max_active_sessions: config.max_sessions_per_user,
            device_label: None,
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: platform_auth::keyed_metadata_digest(
                b"notification-integration-test-key-of-32-bytes",
                account.email.as_bytes(),
            )
            .to_vec(),
        })
        .await
        .unwrap();
    if role != "player" {
        db.open_staff_session(&issue.session_id).await;
    }
    let token = platform_auth::generate_session_token_with_email(
        &config,
        &issue.principal.user_id,
        &issue.principal.username,
        Some(&issue.principal.email),
        role,
        Some(issue.principal.universe_id),
        &issue.session_id,
        issue.principal.auth_epoch,
    )
    .unwrap();
    Actor { id, token }
}

pub async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    actor: &Actor,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {}", actor.token));
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let body = body.map_or_else(Body::empty, |value| Body::from(value.to_string()));
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body()).await.unwrap();
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| panic!("{method} {uri}: {status} {bytes:?}"));
    (status, body)
}
