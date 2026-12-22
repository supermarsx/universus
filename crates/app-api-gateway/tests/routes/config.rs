//! `/api/config` and `/meta/balance` against a real database.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use platform_db::{AccountCreateInput, AuthSessionCreateInput, Database};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

use super::*;

fn router(database: &Database) -> axum::Router {
    build_router_with_dependencies(
        TEST_SERVICE_NAME,
        Some(database.clone()),
        AccountRepository::from_environment(Some(database.clone())),
    )
}

/// A signed-in account: its id and access token.
async fn sign_in(db: &TestDatabase, name: &str, is_admin: bool) -> (i64, String) {
    let database = db.database();
    let account = database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{name}@example.test"),
            password_hash: "!test!".to_string(),
        })
        .await
        .unwrap();
    let account_id = account.id.parse::<i32>().unwrap();
    if is_admin {
        db.grant_staff_role(account_id, "superadmin").await;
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
                b"config-routes-test-key-of-at-least-32-bytes",
                account.email.as_bytes(),
            )
            .to_vec(),
        })
        .await
        .unwrap();
    if is_admin {
        db.open_staff_session(&issue.session_id).await;
    }
    let token = platform_auth::generate_session_token_with_email(
        &config,
        &issue.principal.user_id,
        &issue.principal.username,
        Some(&issue.principal.email),
        &issue.principal.role,
        Some(issue.principal.universe_id),
        &issue.session_id,
        issue.principal.auth_epoch,
    )
    .unwrap();
    (i64::from(account_id), token)
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    (status, response_json(response).await)
}

#[tokio::test]
async fn act_013_an_administrator_changes_and_resets_settings_on_every_instance() {
    let db = TestDatabase::create().await;
    let (admin_id, admin) = sign_in(&db, "ConfigAdmin", true).await;
    let (_, player) = sign_in(&db, "ConfigPlayer", false).await;
    let first = router(&db.database());
    let second = router(&db.database());
    let debris = "/api/config/parameters/combat.debris_field_percentage";

    let change = json!({ "value": 0.45, "reason": "More debris" });
    let (status, _) = call(&first, "PUT", debris, Some(&player), Some(change.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(&first, "PUT", debris, Some(&admin), Some(change)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["value"], "0.45");
    assert_eq!(body["data"]["defaultValue"], "0.3");
    assert_eq!(body["data"]["modified"], true);

    let (_, body) = call(&second, "GET", "/meta/balance", Some(&player), None).await;
    assert_eq!(
        body["data"]["settings"]["combat.debris_field_percentage"],
        0.45
    );
    let (_, body) = call(
        &second,
        "GET",
        "/api/config/history?limit=1",
        Some(&admin),
        None,
    )
    .await;
    let recorded = &body["data"][0];
    assert_eq!(recorded["parameterKey"], "combat.debris_field_percentage");
    assert_eq!(
        (&recorded["oldValue"], &recorded["newValue"]),
        (&json!("0.3"), &json!("0.45"))
    );
    assert_eq!(recorded["changedBy"], admin_id);
    assert_eq!(recorded["changedByUsername"], "ConfigAdmin");
    assert_eq!(recorded["reason"], "More debris");

    for refused in [json!(1.5), json!("many"), Value::Null] {
        let (status, _) = call(
            &first,
            "PUT",
            debris,
            Some(&admin),
            Some(json!({ "value": refused })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    }
    let (status, _) = call(
        &first,
        "PUT",
        "/api/config/parameters/no.such.setting",
        Some(&admin),
        Some(json!({ "value": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = call(
        &second,
        "POST",
        &format!("{debris}/reset"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(
        (status, &body["data"]["value"]),
        (StatusCode::OK, &json!("0.3"))
    );

    let rounds = "/api/config/parameters/combat.max_battle_rounds";
    call(
        &first,
        "PUT",
        rounds,
        Some(&admin),
        Some(json!({ "value": 8 })),
    )
    .await;
    let (status, body) = call(
        &first,
        "POST",
        "/api/config/categories/combat/reset",
        Some(&admin),
        Some(json!({ "reason": "Season start" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .all(|setting| setting["modified"] == false));
    let (_, body) = call(&second, "GET", rounds, Some(&admin), None).await;
    assert_eq!(body["data"]["value"], "6");
    let (_, body) = call(&second, "GET", "/api/config/categories", Some(&admin), None).await;
    let categories = body["data"].as_array().unwrap();
    assert!(categories
        .iter()
        .all(|category| category["modifiedCount"] == 0));
}

#[tokio::test]
async fn set_006_players_see_the_balance_without_secrets_or_limits() {
    let db = TestDatabase::create().await;
    let (_, admin) = sign_in(&db, "SecretAdmin", true).await;
    let (_, player) = sign_in(&db, "CuriousPlayer", false).await;
    let app = router(&db.database());
    // No setting on offer is secret since step 228; the rule stays.
    db.client()
        .await
        .batch_execute(
            "INSERT INTO config_parameters (category_id, parameter_key, parameter_name, data_type,
                                            current_value, default_value, is_secret)
             SELECT category_id, 'events.provider_password', 'Password', 'string', '', '', TRUE
             FROM config_categories WHERE category_name = 'events'",
        )
        .await
        .unwrap();
    let password = "/api/config/parameters/events.provider_password";
    let (status, body) = call(
        &app,
        "PUT",
        password,
        Some(&admin),
        Some(json!({ "value": "hunter2-secret" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&body["data"]["value"], &body["data"]["secret"]),
        (&Value::Null, &json!(true))
    );
    for uri in [password, "/api/config/game-config", "/api/config/history"] {
        let (status, body) = call(&app, "GET", uri, Some(&admin), None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            !body.to_string().contains("hunter2"),
            "{uri} returns the secret"
        );
    }

    let (status, _) = call(&app, "GET", "/meta/balance", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for uri in ["/meta/balance", "/api/meta/balance"] {
        let (status, body) = call(&app, "GET", uri, Some(&player), None).await;
        assert_eq!(status, StatusCode::OK);
        let settings = body["data"]["settings"].as_object().unwrap();
        assert_eq!(settings["resources.starting_metal"], 500);
        assert_eq!(settings["combat.rapid_fire_enabled"], true);
        for private in [
            "notifications.",
            "security.",
            "moderation.",
            "gameplay.auth_",
        ] {
            assert!(
                !settings.keys().any(|key| key.starts_with(private)),
                "{private} is public"
            );
        }
    }
}

#[tokio::test]
async fn settings_answer_503_without_a_working_database() {
    let app = build_router(TEST_SERVICE_NAME);
    let token = dev_token();
    let body = Some(json!({ "value": 1 }));
    let key = "/api/config/parameters/combat.max_battle_rounds";
    for (method, uri, body) in [
        ("GET", "/api/config/parameters", None),
        ("GET", "/meta/balance", None),
        ("PUT", key, body),
    ] {
        let (status, _) = call(&app, method, uri, Some(&token), body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {uri}");
    }

    let db = TestDatabase::create().await;
    let (_, admin) = sign_in(&db, "OutageAdmin", true).await;
    let app = router(&db.database());
    db.client()
        .await
        .batch_execute("ALTER TABLE config_parameters RENAME TO config_parameters_gone")
        .await
        .unwrap();
    let (status, body) = call(&app, "GET", "/api/config/parameters", Some(&admin), None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        !body.to_string().contains("config_parameters"),
        "the reply shows a database error"
    );
}
