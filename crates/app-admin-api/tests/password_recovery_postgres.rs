//! Staff can request delivery to the verified primary address, never choose a new password.

use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::Request;
use axum::Router;
use platform_db::{AccountCreateInput, AuthSessionCreateInput};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn sign_in(db: &TestDatabase, name: &str, role: Option<&str>) -> (i32, String) {
    let database = db.database();
    let account = database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{}@example.test", name.to_lowercase()),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
        })
        .await
        .unwrap();
    let id: i32 = account.id.parse().unwrap();
    if let Some(role) = role {
        db.grant_staff_role(id, role).await;
    }
    let session = platform_auth::generate_secure_id();
    let issue = database
        .create_auth_session(AuthSessionCreateInput {
            account_id: account.id,
            session_id: session.clone(),
            family_id: platform_auth::generate_secure_id(),
            refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: None,
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: vec![1; 32],
        })
        .await
        .unwrap();
    if role.is_some() {
        db.open_staff_session(&session).await;
    }
    let token = platform_auth::generate_session_token_with_email(
        &platform_auth::AuthConfig::from_env(),
        &issue.principal.user_id,
        name,
        None,
        "player",
        Some(issue.principal.universe_id),
        &session,
        issue.principal.auth_epoch,
    )
    .unwrap();
    (id, token)
}

async fn call(app: &Router, route: &str, token: &str, body: Value) -> (u16, Value) {
    let (method, path) = route.split_once(' ').unwrap();
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

fn request(mode: &str) -> Value {
    json!({
        "commandId": platform_auth::generate_secure_id(),
        "reason": "Verified ticket 245",
        "expectedEmail": "pilot@example.test",
        "mode": mode
    })
}

async fn state(sql: &tokio_postgres::Client, id: i32) -> (bool, bool, bool) {
    let row = sql
        .query_one(
            "SELECT password_change_required, staff_reset_pending_at IS NOT NULL,
                staff_reset_last_at IS NOT NULL FROM users WHERE id=$1",
            &[&id],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1), row.get(2))
}

#[tokio::test]
async fn password_recovery_is_scoped_to_the_verified_address_and_rate_limited() {
    let db = TestDatabase::create().await;
    let mut sql = db.client().await;
    let key = platform_db::CommunicationEvidenceKey::new(vec![7; 32]).unwrap();
    let app = app_admin_api::build_router(
        AppState::new(db.database()).with_evidence_key(Some(key.clone())),
    );
    let (own, admin) = sign_in(&db, "Owner", Some("superadmin")).await;
    let (_, helper) = sign_in(&db, "Helper", Some("super_game_master")).await;
    let (id, _) = sign_in(&db, "Pilot", None).await;
    let route = format!("POST /api/admin/users/{id}/password-recovery");
    sql.execute("UPDATE users SET email_verified=FALSE WHERE id=$1", &[&id])
        .await
        .unwrap();
    assert_eq!(call(&app, &route, &admin, request("send")).await.0, 404);
    sql.execute(
        "UPDATE users SET email_verified=TRUE WHERE id IN ($1,$2)",
        &[&id, &own],
    )
    .await
    .unwrap();
    let mut own_request = request("send");
    own_request["expectedEmail"] = json!("owner@example.test");
    assert_eq!(
        call(
            &app,
            &format!("POST /api/admin/users/{own}/password-recovery"),
            &admin,
            own_request
        )
        .await
        .0,
        403
    );
    for mode in ["require", "send", "clear"] {
        assert_eq!(call(&app, &route, &helper, request(mode)).await.0, 403);
    }
    let mut stale = request("require");
    stale["expectedEmail"] = json!("other@example.test");
    let (status, error) = call(&app, &route, &admin, stale).await;
    assert_eq!(status, 409, "{error}");
    assert_eq!(error["error"], "changed_meanwhile");
    assert_eq!(state(&sql, id).await, (false, false, false));

    let require = request("require");
    for _ in 0..2 {
        let (status, reply) = call(&app, &route, &admin, require.clone()).await;
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["data"]["changeOnLogin"], true);
        assert_eq!(reply["data"]["resetQueued"], true);
        assert!(!reply.to_string().contains("@example.test"));
    }
    assert_eq!(state(&sql, id).await, (true, true, true));
    let session = platform_auth::generate_secure_id();
    assert!(matches!(
        db.database()
            .create_auth_session(AuthSessionCreateInput {
                account_id: id.to_string(),
                session_id: session.clone(),
                family_id: platform_auth::generate_secure_id(),
                refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
                refresh_expiry_seconds: 86400,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![1; 32],
            })
            .await,
        Err(platform_db::AuthSessionError::PasswordChangeRequired)
    ));
    let before = sql
        .query_one(
            "SELECT before_state, after_state FROM staff_audit_log ORDER BY id DESC LIMIT 1",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(before.get::<_, Value>(0), json!({"changeOnLogin":false}));
    assert_eq!(
        before.get::<_, Value>(1),
        json!({"resetQueued":true,"changeOnLogin":true})
    );
    let (status, reply) = call(&app, &route, &admin, request("clear")).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["data"]["resetQueued"], false);
    assert_eq!(state(&sql, id).await, (false, true, true));
    for mode in ["send", "require"] {
        let (status, error) = call(&app, &route, &admin, request(mode)).await;
        assert_eq!(status, 409, "{error}");
        assert_eq!(error["error"], "reset_recently_requested");
    }
    let actor = platform_db::CommunicationActor::authenticated_global_service(
        "service:email",
        [
            platform_db::COMMUNICATION_SCOPE_GLOBAL,
            platform_db::COMMUNICATION_SCOPE_DISPATCH,
        ],
    )
    .unwrap();
    let tokens = platform_auth::ActionTokenKey::new(vec![8; 32]).unwrap();
    for _ in 0..2 {
        db.database()
            .dispatch_staff_resets(&actor, &tokens, &key)
            .await
            .unwrap();
    }
    assert_eq!(state(&sql, id).await, (false, false, true));
    let issued = sql.query("SELECT target_email::TEXT FROM auth_action_tokens WHERE user_id=$1 AND purpose='password_reset'", &[&id]).await.unwrap();
    assert_eq!(issued.len(), 1);
    assert_eq!(issued[0].get::<_, String>(0), "pilot@example.test");
    sql.execute("UPDATE users SET staff_reset_last_at=now()-INTERVAL '301 seconds', staff_reset_pending_at=NULL WHERE id=$1", &[&id]).await.unwrap();
    let (status, reply) = call(&app, &route, &admin, request("send")).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(state(&sql, id).await, (false, true, true));
    let tx = sql.transaction().await.unwrap();
    tx.query_one(
        "SELECT set_config('app.communication_actor_subject_hmac',repeat('c',64),true),
                set_config('app.communication_change_reason','test.address_change',true)",
        &[],
    )
    .await
    .unwrap();
    tx.execute(
        "UPDATE users SET email='replacement@example.test' WHERE id=$1",
        &[&id],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(state(&sql, id).await, (false, false, true));
}
