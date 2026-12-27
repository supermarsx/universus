//! A season is a second character, not a second sign-in identity.
use app_api_gateway::{accounts::AccountRepository, routes::build_router_with_dependencies};
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use platform_db::{
    AuthRefreshRotateInput, AuthSessionCreateInput, AuthSessionError, AuthSessionProof,
};
use platform_testkit::TestDatabase;
use tower::ServiceExt;

fn issue_input(user_id: i32) -> AuthSessionCreateInput {
    AuthSessionCreateInput {
        account_id: user_id.to_string(),
        session_id: platform_auth::generate_secure_id(),
        family_id: platform_auth::generate_secure_id(),
        refresh_token_digest: platform_auth::refresh_token_digest(
            &platform_auth::generate_opaque_refresh_token(),
        )
        .to_vec(),
        refresh_expiry_seconds: 3600,
        max_active_sessions: 5,
        device_label: None,
        ip_digest: None,
        user_agent_digest: None,
        account_throttle_digest: vec![1; 32],
    }
}

fn proof(owner: i32, epoch: i64, sid: &str) -> AuthSessionProof {
    AuthSessionProof {
        season_owner: Some((owner, epoch)),
        season_session_id: Some(sid.to_string()),
        password_hash: Some("!season!".into()),
        ..AuthSessionProof::default()
    }
}

fn rotate(input: &AuthSessionCreateInput) -> AuthRefreshRotateInput {
    AuthRefreshRotateInput {
        consumed_token_digest: input.refresh_token_digest.clone(),
        replacement_token_digest: issue_input(1).refresh_token_digest,
        ip_digest: None,
        user_agent_digest: None,
        client_network: None,
        device_label: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seasonal_identity_is_owner_bound_on_issue_access_and_refresh() {
    std::env::set_var("UNIVERSUS_ENV", "test");
    std::env::set_var("JWT_SECRET", "integration-only-jwt-secret");
    std::env::set_var("AUTH_ALLOW_LEGACY_HS256", "true");
    let db = TestDatabase::create().await;
    let database = db.database();
    let sql = db.client().await;
    let owner: i32 = sql
        .query_one(
            "INSERT INTO users (username,email,password_hash,universe_id,email_verified)
        VALUES ('Primary','primary@example.test','unused',1,true) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let character:i32=sql.query_one(
        "INSERT INTO users (username,email,password_hash,universe_id,season_owner_id,email_verified)
         VALUES ('Explorer','avatar@season.invalid','!season!',1,$1,true) RETURNING id",
        &[&owner],
    ).await.unwrap().get(0);
    let user = character.to_string();
    assert!(database
        .account_by_normalized_email("avatar@season.invalid")
        .await
        .unwrap()
        .is_none());
    assert!(!database.set_email_login_enabled(&user, true).await.unwrap());
    let initial = database
        .create_auth_session(issue_input(owner))
        .await
        .unwrap();
    let epoch = initial.principal.auth_epoch;
    sql.execute(
        "UPDATE auth_sessions SET authenticated_at=now()-interval '11 minutes' WHERE session_id=$1",
        &[&initial.session_id],
    )
    .await
    .unwrap();
    assert!(matches!(
        database
            .create_auth_session_with_proof(
                issue_input(character),
                proof(owner, epoch, &initial.session_id)
            )
            .await,
        Err(AuthSessionError::AccountDisabled)
    ));
    sql.execute(
        "UPDATE auth_sessions SET authenticated_at=now()-interval '3 minutes' WHERE session_id=$1",
        &[&initial.session_id],
    )
    .await
    .unwrap();
    for invalid in [
        AuthSessionProof::default(),
        proof(character, epoch, &initial.session_id),
        proof(owner, epoch + 1, &initial.session_id),
        AuthSessionProof {
            staff_site: true,
            ..proof(owner, epoch, &initial.session_id)
        },
    ] {
        assert!(matches!(
            database
                .create_auth_session_with_proof(issue_input(character), invalid)
                .await,
            Err(AuthSessionError::AccountDisabled)
        ));
    }
    let input = issue_input(character);
    let session = database
        .create_auth_session_with_proof(input.clone(), proof(owner, epoch, &initial.session_id))
        .await
        .unwrap();
    assert!(database
        .revoke_auth_session(&owner.to_string(), &initial.session_id)
        .await
        .unwrap());
    let live = database
        .live_auth_session(
            &user,
            &session.session_id,
            session.principal.auth_epoch,
            Some(1),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(live.seasonal);
    assert!(live
        .proof_age_seconds
        .is_some_and(|age| (180..600).contains(&age)));
    assert!(matches!(
        database
            .create_auth_session_with_proof(
                issue_input(character),
                proof(owner, epoch, &initial.session_id)
            )
            .await,
        Err(AuthSessionError::AccountDisabled)
    ));
    assert!(!database
        .renew_auth_session_proof(&user, &session.session_id, true)
        .await
        .unwrap());
    let access = platform_auth::generate_session_token_with_email(
        &platform_auth::AuthConfig::from_env(),
        &user,
        "Explorer",
        None,
        "player",
        Some(1),
        &session.session_id,
        session.principal.auth_epoch,
    )
    .unwrap();
    let app = build_router_with_dependencies(
        "season-test",
        Some(database.clone()),
        AccountRepository::from_environment(Some(database.clone())),
    );
    for (method, path, status) in [
        ("GET", "/api/auth/session", StatusCode::OK),
        ("POST", "/api/auth/oauth/link", StatusCode::FORBIDDEN),
        ("POST", "/api/auth/password/change", StatusCode::FORBIDDEN),
        ("POST", "/api/auth/email/change", StatusCode::FORBIDDEN),
        (
            "POST",
            "/api/auth/passkeys/register/options",
            StatusCode::FORBIDDEN,
        ),
        ("POST", "/api/mcp/tokens", StatusCode::FORBIDDEN),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("Authorization", format!("Bearer {access}"))
            .header("Content-Type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status, "{method} {path}");
    }
    let rotated = rotate(&input);
    let mut next = input.clone();
    next.refresh_token_digest = rotated.replacement_token_digest.clone();
    database.rotate_auth_refresh_token(rotated).await.unwrap();
    database
        .revoke_all_auth_sessions(&owner.to_string())
        .await
        .unwrap();
    assert!(database
        .live_auth_session(
            &user,
            &session.session_id,
            session.principal.auth_epoch,
            Some(1)
        )
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        database.rotate_auth_refresh_token(rotate(&next)).await,
        Err(AuthSessionError::InvalidToken)
    ));
    for field in [
        "is_banned",
        "privacy_erasure_pending",
        "privacy_restriction_active",
    ] {
        let epoch: i64 = sql
            .query_one("SELECT auth_epoch FROM users WHERE id=$1", &[&owner])
            .await
            .unwrap()
            .get(0);
        let initial = database
            .create_auth_session(issue_input(owner))
            .await
            .unwrap();
        let input = issue_input(character);
        let issue = database
            .create_auth_session_with_proof(input.clone(), proof(owner, epoch, &initial.session_id))
            .await
            .unwrap();
        sql.execute(
            &format!("UPDATE users SET {field}=true WHERE id=$1"),
            &[&owner],
        )
        .await
        .unwrap();
        assert!(database
            .live_auth_session(
                &user,
                &issue.session_id,
                issue.principal.auth_epoch,
                Some(1)
            )
            .await
            .unwrap()
            .is_none());
        assert!(matches!(
            database.rotate_auth_refresh_token(rotate(&input)).await,
            Err(AuthSessionError::InvalidToken)
        ));
        sql.execute(
            &format!("UPDATE users SET {field}=false WHERE id=$1"),
            &[&owner],
        )
        .await
        .unwrap();
        assert!(database
            .live_auth_session(
                &user,
                &issue.session_id,
                issue.principal.auth_epoch,
                Some(1)
            )
            .await
            .unwrap()
            .is_none());
    }
}
