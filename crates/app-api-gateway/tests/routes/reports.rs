//! Tests of `routes/reports.rs`; they belong to the owner of that file.

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use hyper::body::to_bytes;
use platform_db::{AccountCreateInput, AccountRow, AuthSessionCreateInput, Database};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn token(database: &Database, account: &AccountRow) -> String {
    let config = platform_auth::AuthConfig {
        jwt_secret: "default-secret".to_string(),
        jwt_expiry_seconds: 86_400,
        ..platform_auth::AuthConfig::default()
    };
    let session_id = platform_auth::generate_secure_id();
    let family_id = platform_auth::generate_secure_id();
    let refresh_token = platform_auth::generate_opaque_refresh_token();
    let issue = database
        .create_auth_session(AuthSessionCreateInput {
            account_id: account.id.clone(),
            session_id,
            family_id,
            refresh_token_digest: platform_auth::refresh_token_digest(&refresh_token).to_vec(),
            refresh_expiry_seconds: config.refresh_expiry_seconds,
            max_active_sessions: config.max_sessions_per_user,
            device_label: Some("report route fixture".to_string()),
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: platform_auth::keyed_metadata_digest(
                b"report-integration-test-key-at-least-32-bytes",
                account.email.as_bytes(),
            )
            .to_vec(),
        })
        .await
        .unwrap();
    platform_auth::generate_session_token_with_email(
        &config,
        &issue.principal.user_id,
        &issue.principal.username,
        Some(&issue.principal.email),
        &issue.principal.role,
        Some(issue.principal.universe_id),
        &issue.session_id,
        issue.principal.auth_epoch,
    )
    .unwrap()
}

async fn call(
    app: &Router,
    token: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body()).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hostile_missions_sent_over_http_give_readable_private_reports() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let mut tokens = Vec::new();
    let mut planets = Vec::new();
    for name in ["Raider", "Settler", "Bystander"] {
        let account = database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{}@example.test", name.to_ascii_lowercase()),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
        tokens.push(token(&database, &account).await);
        planets.push(
            database
                .gameplay_planets_for_user(&account.id)
                .await
                .unwrap()
                .remove(0),
        );
    }
    client
        .batch_execute(
            "UPDATE planets SET battleship = 50, espionage_probe = 5, rocket_launcher = 2,
                    metal = 100000, crystal = 100000, deuterium = 100000;
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 5;
             UPDATE config_parameters SET current_value = 'false'
             WHERE parameter_key = 'combat.noob_protection_enabled';",
        )
        .await
        .unwrap();
    let target = client
        .query_one(
            "SELECT galaxy, system, position FROM planets WHERE id = $1::TEXT::INTEGER",
            &[&planets[1].id],
        )
        .await
        .unwrap();
    let app = build_router_with_dependencies(
        "reports-test",
        Some(database.clone()),
        AccountRepository::from_environment(Some(database.clone())),
    );
    let (raider, settler, bystander) = (&tokens[0], &tokens[1], &tokens[2]);
    for (mission, ship, count) in [
        ("attack", "battleship", 50),
        ("espionage", "espionageProbe", 5),
    ] {
        let (status, body) = call(
            &app,
            raider,
            "POST",
            "/api/fleet/send",
            Some(json!({
                "commandId": mission,
                "mission": mission,
                "originPlanetId": planets[0].id,
                "targetKind": "planet",
                "targetGalaxy": target.get::<_, i32>("galaxy"),
                "targetSystem": target.get::<_, i32>("system"),
                "targetPosition": target.get::<_, i32>("position"),
                "ships": [{"shipType": ship, "count": count}]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    client
        .batch_execute("UPDATE fleets SET phase_due_at = departed_at")
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let tick = database
        .process_due_fleet_missions("report-test", 10, 30)
        .await
        .unwrap();
    assert_eq!((tick.arrivals, tick.failed), (2, 0));

    let mut details = Vec::new();
    for (reader, role) in [(raider, "attacker"), (settler, "defender")] {
        let (status, list) = call(&app, reader, "GET", "/api/reports/combat", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["data"].as_array().unwrap().len(), 1);
        assert_eq!(list["data"][0]["role"], role);
        let path = format!("/api/reports/combat/{}", list["data"][0]["reportId"]);
        let (status, report) = call(&app, reader, "GET", &path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["data"]["attacker"]["forces"]["battleship"], 50);
        assert_eq!(report["data"]["defender"]["username"], "Settler");
        assert!(!report["data"]["rounds"].as_array().unwrap().is_empty());
        assert!(!report.to_string().to_ascii_lowercase().contains("seed"));
        details.push(path);
    }
    assert_eq!(details[0], details[1]);

    let (status, spied) = call(&app, raider, "GET", "/api/reports/espionage", None).await;
    assert_eq!(status, StatusCode::OK);
    let report = &spied["data"][0];
    assert!(report["resources"]["metal"].is_number());
    // Equal levels reveal resources only; the rest is unknown, not zero.
    assert!(report["defenses"].is_null());
    assert_eq!(
        report["unknown"],
        json!(["ships", "defenses", "buildings", "research"])
    );
    assert!(!report.to_string().contains("hance"), "{report}");
    let spy_path = format!("/api/reports/espionage/{}", report["reportId"]);
    assert_eq!(
        call(&app, raider, "GET", &spy_path, None).await.0,
        StatusCode::OK
    );

    for (reader, path) in [
        (bystander, details[0].as_str()),
        (bystander, spy_path.as_str()),
        (settler, spy_path.as_str()),
        (raider, "/api/reports/combat/999999"),
        (raider, "/api/reports/combat/none"),
    ] {
        let (status, _) = call(&app, reader, "GET", path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }

    // CMB-018: the raider shows it to the alliance, and takes it back.
    let share = format!("{}/share", details[0]);
    let (status, refused) = call(&app, raider, "PUT", &share, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "not_member");
    assert_eq!(
        call(&app, bystander, "PUT", &share, None).await.0,
        StatusCode::NOT_FOUND
    );
    client
        .batch_execute(
            "INSERT INTO alliances (name, tag, founder_id)
             SELECT 'Raiders', 'RAID', id FROM users WHERE username = 'Raider';
             INSERT INTO alliance_members (alliance_id, user_id)
             SELECT alliances.id, users.id FROM alliances, users
             WHERE tag = 'RAID' AND username IN ('Raider', 'Bystander') ON CONFLICT DO NOTHING;",
        )
        .await
        .unwrap();
    let shared = "/api/reports/combat/shared";
    assert_eq!(
        call(&app, raider, "PUT", &share, None).await.0,
        StatusCode::OK
    );
    let (_, list) = call(&app, bystander, "GET", shared, None).await;
    assert_eq!(list["data"][0]["sharedBy"], "Raider");
    let (status, seen) = call(&app, bystander, "GET", &details[0], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(seen["data"]["sharedBy"], "Raider");
    assert!(seen["data"]["defender"]["technology"].is_null());
    let (_, own) = call(&app, raider, "GET", &details[0], None).await;
    assert_eq!(
        own["data"]["sharing"],
        json!({"inAlliance": true, "shared": true})
    );
    assert_eq!(
        call(&app, raider, "DELETE", &share, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, bystander, "GET", &details[0], None).await.0,
        StatusCode::NOT_FOUND
    );

    // A database error is reported, never shown as an empty inbox.
    client
        .batch_execute("ALTER TABLE combat_reports RENAME TO combat_reports_away")
        .await
        .unwrap();
    for path in ["/api/reports/combat", details[0].as_str()] {
        let (status, _) = call(&app, raider, "GET", path, None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
    }
}
