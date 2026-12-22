use axum::body::Body;
use axum::http::{Request, StatusCode};
use platform_db::{AuthSessionCreateInput, Database};
use platform_testkit::TestDatabase;
use tower::ServiceExt;

const SECRET: &str = "live-session-integration-secret";

fn session_id(fixture: u8) -> String {
    format!("live-session-{fixture:0<40}")
}

async fn token(database: &Database, user_id: i32, fixture: u8) -> String {
    let issue = database
        .create_auth_session(AuthSessionCreateInput {
            account_id: user_id.to_string(),
            session_id: session_id(fixture),
            family_id: format!("live-family-{fixture:0<40}"),
            refresh_token_digest: vec![fixture; 32],
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: None,
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: vec![fixture + 20; 32],
        })
        .await
        .unwrap();
    platform_auth::generate_session_token_with_email(
        &platform_auth::AuthConfig {
            jwt_secret: SECRET.to_string(),
            ..platform_auth::AuthConfig::default()
        },
        &issue.principal.user_id,
        &issue.principal.username,
        None,
        // The stored role must win over this one.
        "admin",
        Some(issue.principal.universe_id),
        &issue.session_id,
        issue.principal.auth_epoch,
    )
    .unwrap()
}

async fn status(database: &Database, path: &str, token: &str) -> StatusCode {
    let state = app_admin_api::state::AppState::new(database.clone());
    app_admin_api::build_router(state)
        .oneshot(
            Request::get(path)
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test(flavor = "multi_thread")]
async fn admin_access_ends_with_the_session() {
    std::env::set_var("JWT_SECRET", SECRET);
    std::env::set_var("AUTH_ALLOW_LEGACY_HS256", "true");
    let path = app_admin_api::route_policies()
        .iter()
        .find(|route| {
            route.method == "GET"
                && matches!(
                    route.policy,
                    app_admin_api::auth::AdminPolicy::Permission { .. }
                )
                && !route.path.contains(':')
        })
        .unwrap()
        .path;
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let rows = client
        .query(
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES ('LiveAdmin', 'live-admin@example.test', '!test!', 1, FALSE),
                    ('LivePlayer', 'live-player@example.test', '!test!', 1, FALSE),
                    ('LiveOwner', 'live-owner@example.test', '!test!', 1, FALSE)
             RETURNING id",
            &[],
        )
        .await
        .unwrap();
    let database = db.database();
    let admin: i32 = rows[0].get(0);
    db.grant_staff_role(admin, "superadmin").await;
    db.grant_staff_role(rows[2].get(0), "superadmin").await;
    let first = token(&database, admin, 1).await;
    db.open_staff_session(&session_id(1)).await;
    let player = token(&database, rows[1].get(0), 2).await;
    let accepted = status(&database, path, &first).await;
    assert!(
        accepted != StatusCode::UNAUTHORIZED && accepted != StatusCode::FORBIDDEN,
        "{path}: {accepted}"
    );
    assert_eq!(
        status(&database, path, &player).await,
        StatusCode::FORBIDDEN
    );

    client
        .execute("UPDATE users SET is_banned = TRUE WHERE id = $1", &[&admin])
        .await
        .unwrap();
    assert_eq!(
        status(&database, path, &first).await,
        StatusCode::UNAUTHORIZED
    );
}
