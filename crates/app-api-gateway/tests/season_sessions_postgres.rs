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
    // Issuance itself consumes the primary, even when the caller never
    // follows up with a separate sign-out.
    assert!(!database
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

#[tokio::test]
async fn switches_consume_the_source_and_restore_only_original_primary_proof() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let sql = db.client().await;
    sql.batch_execute(
        "INSERT INTO universes (id,name,speed) VALUES (2,'Blue',1),(3,'Green',1);
         INSERT INTO users (username,email,password_hash,universe_id,email_verified)
         VALUES ('Home','home@example.test','unused',1,true),
                ('Other','other@example.test','unused',1,true);
         INSERT INTO users (username,email,password_hash,universe_id,season_owner_id,email_verified)
         SELECT name,name||'@season.invalid','!season!',world,id,true
         FROM users CROSS JOIN (VALUES ('BluePilot',2),('GreenPilot',3)) AS pilots(name,world)
         WHERE username='Home';",
    )
    .await
    .unwrap();
    let users = sql.query("SELECT id FROM users WHERE username IN ('BluePilot','GreenPilot','Home','Other') ORDER BY username", &[]).await.unwrap();
    let [blue, green, home, other] = std::array::from_fn(|i| users[i].get::<_, i32>(0));
    let mut origin = issue_input(home);
    origin.refresh_expiry_seconds = 1800;
    let start = database
        .create_auth_session_with_proof(
            origin.clone(),
            AuthSessionProof {
                second_factor: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let epoch = start.principal.auth_epoch;
    sql.execute(
        "UPDATE auth_sessions SET authenticated_at=now()-interval '1 hour',
          second_factor_at=now()-interval '1 hour' WHERE session_id=$1",
        &[&start.session_id],
    )
    .await
    .unwrap();
    sql.execute(
        "INSERT INTO auth_second_factors(user_id,secret_key_id,secret_nonce,secret_ciphertext,confirmed_at)
         VALUES ($1,'test',decode(repeat('00',12),'hex'),decode(repeat('00',32),'hex'),now()-interval '1 day')", &[&home]
    ).await.unwrap();
    let switch = |sid: &str| AuthSessionProof {
        linked_switch: true,
        password_hash: None,
        ..proof(home, epoch, sid)
    };
    let child = database
        .create_auth_session_with_proof(issue_input(blue), switch(&start.session_id))
        .await
        .unwrap();
    let linked = database
        .linked_session_owner(&blue.to_string(), &child.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((linked.0.id, linked.1), (home.to_string(), epoch));
    assert!(database
        .linked_session_owner(&other.to_string(), &child.session_id)
        .await
        .unwrap()
        .is_none());
    for (target, invalid) in [
        (other, switch(&child.session_id)),
        (
            home,
            AuthSessionProof {
                season_owner: Some((other, epoch)),
                ..switch(&child.session_id)
            },
        ),
        (
            home,
            AuthSessionProof {
                second_factor: true,
                ..switch(&child.session_id)
            },
        ),
        (
            home,
            AuthSessionProof {
                staff_site: true,
                ..switch(&child.session_id)
            },
        ),
        (green, switch(&start.session_id)),
    ] {
        assert!(matches!(
            database
                .create_auth_session_with_proof(issue_input(target), invalid)
                .await,
            Err(AuthSessionError::AccountDisabled)
        ));
    }
    let sibling = database
        .create_auth_session_with_proof(issue_input(green), switch(&child.session_id))
        .await
        .unwrap();
    let back = database
        .create_auth_session_with_proof(issue_input(home), switch(&sibling.session_id))
        .await
        .unwrap();
    assert_eq!(back.family_id, start.family_id);
    assert_eq!(back.expires_at_unix, start.expires_at_unix);
    let live = database
        .live_auth_session(&home.to_string(), &back.session_id, epoch, Some(1))
        .await
        .unwrap()
        .unwrap();
    assert!(!live.seasonal && !live.staff_site && live.second_factor_verified);
    assert!(live.proof_age_seconds.unwrap() >= 3600);
    assert!(sql
        .query_one(
            "SELECT a.authenticated_at=b.authenticated_at AND a.second_factor_at=b.second_factor_at
         FROM auth_sessions a, auth_sessions b WHERE a.session_id=$1 AND b.session_id=$2",
            &[&start.session_id, &back.session_id]
        )
        .await
        .unwrap()
        .get::<_, bool>(0));
    let last = database
        .create_auth_session_with_proof(issue_input(blue), switch(&back.session_id))
        .await
        .unwrap();
    // A pre-migration character with no chain cannot borrow proof, even
    // from a fresh login for the correct owner.
    sql.execute(
        "UPDATE auth_sessions SET season_root_sid=NULL WHERE session_id=$1",
        &[&last.session_id],
    )
    .await
    .unwrap();
    let without_factor = database
        .create_auth_session(issue_input(home))
        .await
        .unwrap();
    assert!(matches!(
        database
            .create_auth_session_with_proof(issue_input(blue), switch(&without_factor.session_id))
            .await,
        Err(AuthSessionError::AccountDisabled)
    ));
    assert!(database
        .linked_session_owner(&blue.to_string(), &last.session_id)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        database
            .create_auth_session_with_proof(issue_input(home), switch(&last.session_id))
            .await,
        Err(AuthSessionError::AccountDisabled)
    ));
    assert!(matches!(
        database.rotate_auth_refresh_token(rotate(&origin)).await,
        Err(AuthSessionError::InvalidToken)
    ));
    assert!(database
        .live_auth_session(
            &blue.to_string(),
            &last.session_id,
            last.principal.auth_epoch,
            Some(2)
        )
        .await
        .unwrap()
        .is_none());
}
