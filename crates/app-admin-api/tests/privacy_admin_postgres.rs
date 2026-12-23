use app_admin_api::privacy;
use app_admin_api::state::AppState;
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use platform_db::{
    AuthSessionCreateInput, Database, PrivacyRequestCreateInput, PrivacyRequestType,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

fn session_id(fixture: u8) -> String {
    format!("privacy-admin-session-{fixture:0<40}")
}

async fn token(database: &Database, user_id: i32, fixture: u8) -> String {
    let issue = database
        .create_auth_session(AuthSessionCreateInput {
            account_id: user_id.to_string(),
            session_id: session_id(fixture),
            family_id: format!("privacy-admin-family-{fixture:0<40}"),
            refresh_token_digest: vec![fixture; 32],
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: Some("privacy admin integration".to_string()),
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: vec![fixture.saturating_add(20); 32],
        })
        .await
        .unwrap();
    platform_auth::generate_session_token_with_email(
        &platform_auth::AuthConfig {
            jwt_secret: "privacy-admin-integration-secret".to_string(),
            jwt_expiry_seconds: 3600,
            ..platform_auth::AuthConfig::default()
        },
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

fn privacy_request(universe_id: i64, user_id: i32, key: &str) -> PrivacyRequestCreateInput {
    PrivacyRequestCreateInput {
        universe_id,
        user_id,
        request_type: PrivacyRequestType::Erasure,
        idempotency_key: key.to_string(),
        request_source: "privacy_admin_postgres".to_string(),
        requester_ip_digest: None,
        encrypted_payload: None,
        erasure_cooling_off_seconds: Some(0),
    }
}

async fn call(
    app: axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    payload: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let body = if let Some(payload) = payload {
        builder = builder.header("content-type", "application/json");
        Body::from(payload.to_string())
    } else {
        Body::empty()
    };
    let response = app.oneshot(builder.body(body).unwrap()).await.unwrap();
    let status = response.status();
    assert_eq!(response.headers()["cache-control"], "no-store, max-age=0");
    let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn privacy_admin_requires_live_tenant_admin_and_preserves_dual_control() {
    std::env::set_var("JWT_SECRET", "privacy-admin-integration-secret");
    std::env::set_var("AUTH_ALLOW_LEGACY_HS256", "true");
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .execute(
            "INSERT INTO universes (id, name, speed, registration_open)
             VALUES (2, 'Admin tenant two', 1, TRUE) ON CONFLICT DO NOTHING",
            &[],
        )
        .await
        .unwrap();
    let rows = client
        .query(
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES
                ('PrivacyAdminOne', 'privacy-admin-one@example.test', '!test!', 1, FALSE),
                ('PrivacyAdminTwo', 'privacy-admin-two@example.test', '!test!', 1, FALSE),
                ('PrivacyBoss', 'privacy-boss@example.test', '!test!', 1, FALSE),
                ('PrivacyPlayer', 'privacy-player@example.test', '!test!', 1, FALSE),
                ('PrivacySubject', 'privacy-subject@example.test', '!test!', 1, FALSE),
                ('PrivacyOtherTenant', 'privacy-other@example.test', '!test!', 2, FALSE)
             RETURNING id, username",
            &[],
        )
        .await
        .unwrap();
    let id = |name: &str| {
        rows.iter()
            .find(|row| row.get::<_, String>("username") == name)
            .unwrap()
            .get::<_, i32>("id")
    };
    let admin_one = id("PrivacyAdminOne");
    let admin_two = id("PrivacyAdminTwo");
    let player = id("PrivacyPlayer");
    let subject = id("PrivacySubject");
    let other = id("PrivacyOtherTenant");
    let database = db.database();
    let request = database
        .create_privacy_request(privacy_request(1, subject, "admin-erasure-one"))
        .await
        .unwrap();
    let other_request = database
        .create_privacy_request(privacy_request(2, other, "admin-erasure-other"))
        .await
        .unwrap();
    // These two look after the first universe, and somebody else after all.
    for admin in [admin_one, admin_two] {
        client
            .execute(
                "INSERT INTO staff_role_grants (user_id, role_id, universe_id, reason)
                 SELECT $1, id, 1, 'test' FROM roles WHERE name = 'privacy_officer'",
                &[&admin],
            )
            .await
            .unwrap();
    }
    let boss = id("PrivacyBoss");
    db.grant_staff_role(boss, "superadmin").await;
    let admin_one_token = token(&database, admin_one, 1).await;
    let admin_two_token = token(&database, admin_two, 2).await;
    let boss_token = token(&database, boss, 4).await;
    for fixture in [1, 2, 4] {
        db.open_staff_session(&session_id(fixture)).await;
    }
    let player_token = token(&database, player, 3).await;
    let app = privacy::router(AppState::new(database.clone()));

    assert_eq!(
        call(
            app.clone(),
            Method::GET,
            "/api/admin/privacy/requests",
            None,
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            app.clone(),
            Method::GET,
            "/api/admin/privacy/requests",
            Some(&player_token),
            None,
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (_, list) = call(
        app.clone(),
        Method::GET,
        "/api/admin/privacy/requests?requestType=erasure&limit=10",
        Some(&admin_one_token),
        None,
    )
    .await;
    assert_eq!(list["data"]["requests"].as_array().unwrap().len(), 1);
    assert_eq!(list["data"]["requests"][0]["id"], request.id);
    // PRV-018: in a month, and not late.
    let asked = list["data"]["requests"][0]["requestedAtUnix"]
        .as_i64()
        .unwrap();
    let due = list["data"]["requests"][0]["dueAtUnix"].as_i64().unwrap();
    assert!((28..=31).contains(&((due - asked + 43_200) / 86_400)));
    assert_eq!(list["data"]["requests"][0]["overdue"], false);
    assert_ne!(list["data"]["requests"][0]["id"], other_request.id);
    assert_eq!(
        call(
            app.clone(),
            Method::GET,
            &format!("/api/admin/privacy/requests/{}", other_request.id),
            Some(&admin_one_token),
            None,
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // A right for all universes shows the requests of all.
    let (_, list) = call(
        app.clone(),
        Method::GET,
        "/api/admin/privacy/requests?requestType=erasure&limit=10",
        Some(&boss_token),
        None,
    )
    .await;
    assert_eq!(list["data"]["requests"].as_array().unwrap().len(), 2);

    let approve = |version| {
        json!({
            "decision": "approve",
            "reasonCode": "verified_subject_request",
            "expectedVersion": version
        })
    };
    // Nobody decides on their own request, whatever its state, and the log says who tried.
    let mut own = privacy_request(1, admin_one, "admin-own-export");
    own.request_type = PrivacyRequestType::Export;
    own.erasure_cooling_off_seconds = None;
    let own = database.create_privacy_request(own).await.unwrap();
    let own_path = format!("/api/admin/privacy/requests/{}/decisions", own.id);
    for (decision, version) in [
        ("approve", own.version),
        ("reject", own.version),
        ("apply_legal_hold", own.version),
        ("release_legal_hold", own.version + 7),
    ] {
        let mut body = approve(version);
        body["decision"] = json!(decision);
        let (status, refused) = call(
            app.clone(),
            Method::POST,
            &own_path,
            Some(&admin_one_token),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{decision}: {refused}");
        assert_eq!(refused["code"], "privacy_own_request");
    }
    let row = client
        .query_one(
            "SELECT (SELECT COUNT(*) FROM staff_audit_log
                     WHERE actor_user_id = $1 AND result = 'refused'
                       AND refusal = 'privacy_own_request') AS logged,
                    (SELECT COUNT(*) FROM privacy_admin_decisions WHERE request_id = $2) AS decided",
            &[&admin_one, &own.id],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, i64>("logged"), 4);
    assert_eq!(row.get::<_, i64>("decided"), 0);

    let (status, first) = call(
        app.clone(),
        Method::POST,
        &format!("/api/admin/privacy/requests/{}/decisions", request.id),
        Some(&admin_one_token),
        Some(approve(request.version)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["data"]["status"], "in_review");
    let current_version = first["data"]["version"].as_i64().unwrap();
    assert_eq!(
        call(
            app.clone(),
            Method::POST,
            &format!("/api/admin/privacy/requests/{}/decisions", request.id),
            Some(&admin_two_token),
            Some(approve(request.version)),
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, second) = call(
        app.clone(),
        Method::POST,
        &format!("/api/admin/privacy/requests/{}/decisions", request.id),
        Some(&admin_two_token),
        Some(approve(current_version)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["data"]["status"], "queued");
    let decision_count: i64 = client
        .query_one(
            "SELECT COUNT(*) FROM privacy_admin_decisions WHERE request_id = $1",
            &[&request.id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(decision_count, 2);

    // The last superadmin could not lose the role.
    db.grant_staff_role(other, "superadmin").await;
    for (admin, token, refused) in [
        (admin_one, &admin_one_token, StatusCode::FORBIDDEN),
        // This one is signed out as well.
        (boss, &boss_token, StatusCode::UNAUTHORIZED),
    ] {
        client
            .execute(
                "DELETE FROM staff_role_grants WHERE user_id = $1",
                &[&admin],
            )
            .await
            .unwrap();
        assert_eq!(
            call(
                app.clone(),
                Method::GET,
                "/api/admin/privacy/requests",
                Some(token),
                None,
            )
            .await
            .0,
            refused
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_admin_releases_a_restriction_and_sets_the_retention_period() {
    std::env::set_var("JWT_SECRET", "privacy-admin-integration-secret");
    std::env::set_var("AUTH_ALLOW_LEGACY_HS256", "true");
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let rows = client
        .query(
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES
                ('ReleaseAdmin', 'release-admin@example.test', '!test!', 1, FALSE),
                ('ReleasePlayer', 'release-player@example.test', '!test!', 1, FALSE)
             RETURNING id",
            &[],
        )
        .await
        .unwrap();
    let (admin, player): (i32, i32) = (rows[0].get(0), rows[1].get(0));
    let database = db.database();
    let mut input = privacy_request(1, player, "admin-release-restriction");
    input.request_type = PrivacyRequestType::Restriction;
    database.create_privacy_request(input).await.unwrap();
    let jobs = database
        .claim_privacy_jobs("admin-release-worker", Some(1), 1, 30)
        .await
        .unwrap();
    database
        .complete_privacy_restriction_job(jobs[0].id, "admin-release-worker")
        .await
        .unwrap();
    db.grant_staff_role(admin, "superadmin").await;
    let admin_token = token(&database, admin, 5).await;
    db.open_staff_session(&session_id(5)).await;
    let app = privacy::router(AppState::new(database.clone()));
    let restriction = format!("/api/admin/privacy/restrictions/{player}");
    let release = format!("{restriction}/release");
    let reason = json!({"reasonCode": "support_ticket"});

    assert_eq!(
        call(
            app.clone(),
            Method::POST,
            &release,
            None,
            Some(reason.clone())
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, state) = call(
        app.clone(),
        Method::GET,
        &restriction,
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["data"]["active"], true);
    let (status, released) = call(
        app.clone(),
        Method::POST,
        &release,
        Some(&admin_token),
        Some(reason.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(released["data"]["active"], false);
    assert_eq!(released["data"]["events"][0]["actorType"], "admin");
    assert_eq!(released["data"]["events"][0]["actorUserId"], admin);
    assert_eq!(
        released["data"]["events"][0]["reasonCode"],
        "support_ticket"
    );
    assert_eq!(
        call(
            app.clone(),
            Method::POST,
            &release,
            Some(&admin_token),
            Some(reason)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    let settings = "/api/admin/privacy/retention/settings";
    let (status, current) =
        call(app.clone(), Method::GET, settings, Some(&admin_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(current["data"]["evidenceRetentionMonths"], 6);
    assert_eq!(current["data"]["requestDueMonths"], 1);
    let (status, changed) = call(
        app.clone(),
        Method::PUT,
        settings,
        Some(&admin_token),
        Some(json!({"evidenceRetentionMonths": 6, "requestDueMonths": 2, "reasonCode": "advice"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changed["data"]["requestDueMonths"], 2);
    for (months, expected) in [
        (72, StatusCode::BAD_REQUEST),
        (4, StatusCode::OK),
        (4, StatusCode::CONFLICT),
    ] {
        let (status, _) = call(
            app.clone(),
            Method::PUT,
            settings,
            Some(&admin_token),
            Some(json!({"evidenceRetentionMonths": months, "reasonCode": "shorter_policy"})),
        )
        .await;
        assert_eq!(status, expected, "{months} months");
    }
}

/// RET-009, PRV-014 and PRV-018 through the routes that the admin pages use.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn staff_allow_the_deletion_change_periods_and_place_holds() {
    std::env::set_var("JWT_SECRET", "privacy-admin-integration-secret");
    std::env::set_var("AUTH_ALLOW_LEGACY_HS256", "true");
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash, universe_id, is_bot) VALUES
                (901, 'RetentionAdmin', 'retention-admin@example.test', '!test!', 1, FALSE),
                (902, 'NoStaff', 'no-staff@example.test', '!test!', 1, FALSE),
                (903, 'Held', 'held@example.test', '!test!', 1, FALSE);
             INSERT INTO notifications (user_id, notification_type_id, title, message, created_at)
             SELECT account, (SELECT min(id) FROM notification_types), 'Old', 'Old',
                    now() - INTERVAL '7 months'
             FROM unnest(ARRAY[902, 902, 903]) AS account",
        )
        .await
        .unwrap();
    let database = db.database();
    db.grant_staff_role(901, "superadmin").await;
    let staff = token(&database, 901, 6).await;
    db.open_staff_session(&session_id(6)).await;
    let nobody = token(&database, 902, 7).await;
    let app = privacy::router(AppState::new(database.clone()));
    let send = |method: Method, path: &str, body: Option<Value>| {
        let (app, staff) = (app.clone(), staff.clone());
        let uri = format!("/api/admin/privacy/{path}");
        async move { call(app, method, &uri, Some(&staff), body).await }
    };

    for (method, path, body) in [
        (Method::GET, "retention/categories", None),
        (Method::GET, "holds", None),
        (
            Method::POST,
            "retention/approval",
            Some(json!({"reason": "Looked at the numbers"})),
        ),
        (
            Method::PUT,
            "retention/categories/chat",
            Some(json!({"months": 3, "reason": "Shorter"})),
        ),
        (
            Method::POST,
            "bot-removals/approval",
            Some(
                json!({"reasonCode": "clean_up", "requests": [{"shardId": "shard-1", "id": 1, "version": 1}]}),
            ),
        ),
        (Method::GET, "bot-removals", None),
    ] {
        let uri = format!("/api/admin/privacy/{path}");
        let (status, _) = call(app.clone(), method, &uri, Some(&nobody), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }

    // A hold first, so that the dry run shows it.
    let hold = json!({"userId": 903, "reason": "Asked for by a court"});
    let (status, placed) = send(Method::POST, "holds", Some(hold.clone())).await;
    assert_eq!(status, StatusCode::OK, "{placed}");
    let (status, _) = send(Method::POST, "holds", Some(hold)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    for (user, reason, review, expected) in [
        (903, "short", None, StatusCode::BAD_REQUEST),
        (904, "Nobody has that number", None, StatusCode::NOT_FOUND),
        (
            902,
            "A day in the past",
            Some("2020-01-01"),
            StatusCode::BAD_REQUEST,
        ),
        (902, "No day at all", Some("soon"), StatusCode::BAD_REQUEST),
    ] {
        let body = json!({"userId": user, "reason": reason, "reviewOn": review});
        let (status, answer) = send(Method::POST, "holds", Some(body)).await;
        assert_eq!(status, expected, "{answer}");
    }
    let (_, holds) = send(Method::GET, "holds", None).await;
    let held = &holds["data"]["holds"][0];
    assert_eq!(held["userId"], 903);
    assert_eq!(held["source"], "account");
    assert_eq!(held["reviewDue"], false);
    let hold_id = held["id"].as_i64().unwrap();
    let day: String = client
        .query_one("SELECT (CURRENT_DATE + 30)::TEXT", &[])
        .await
        .unwrap()
        .get(0);
    let (status, answer) = send(
        Method::POST,
        &format!("holds/{hold_id}/review"),
        Some(json!({"source": "account", "reason": "The case is still open", "reviewOn": day})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (_, holds) = send(Method::GET, "holds", None).await;
    assert_eq!(holds["data"]["holds"][0]["reviewOn"], day);

    let of = |answer: &Value, code: &str| -> Value {
        answer["data"]["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|category| category["category"] == code)
            .unwrap_or_else(|| panic!("no {code} in {answer}"))
            .clone()
    };
    let (status, dry_run) = send(Method::GET, "retention/categories?count=true", None).await;
    assert_eq!(status, StatusCode::OK, "{dry_run}");
    let holding = dry_run["data"]["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|category| {
            category["tables"]
                .as_array()
                .unwrap()
                .contains(&json!("notifications"))
        })
        .unwrap()
        .clone();
    assert_eq!(holding["due"], 2);
    assert_eq!(holding["held"], 1);
    assert_eq!(holding["months"], 6);
    assert!(dry_run["data"]["approval"].is_null());

    let (status, _) = send(
        Method::POST,
        "retention/approval",
        Some(json!({"reason": "Looked at the numbers"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        Method::POST,
        "retention/approval",
        Some(json!({"reason": "Looked at the numbers"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let long = "A partner needs the chat for longer than that";
    for (category, months, reason, expected) in [
        ("chat", 0, long, StatusCode::BAD_REQUEST),
        ("chat", 25, long, StatusCode::BAD_REQUEST),
        ("chat", 9, "too short", StatusCode::BAD_REQUEST),
        ("financial", 9, long, StatusCode::BAD_REQUEST),
        ("everything", 3, long, StatusCode::NOT_FOUND),
        ("chat", 9, long, StatusCode::OK),
        ("chat", 9, long, StatusCode::CONFLICT),
        ("chat", 3, "Shorter", StatusCode::OK),
    ] {
        let (status, answer) = send(
            Method::PUT,
            &format!("retention/categories/{category}"),
            Some(json!({"months": months, "reason": reason})),
        )
        .await;
        assert_eq!(status, expected, "{category} {months}: {answer}");
    }
    let (_, now) = send(Method::GET, "retention/categories", None).await;
    assert_eq!(of(&now, "chat")["months"], 3);
    assert_eq!(of(&now, "chat")["changedBy"], 901);
    assert_eq!(now["data"]["approval"]["approvedBy"], 901);

    let (status, _) = send(
        Method::POST,
        &format!("holds/{hold_id}/release"),
        Some(json!({"reason": "The case is closed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, holds) = send(Method::GET, "holds", None).await;
    assert_eq!(holds["data"]["holds"], json!([]));

    let recorded: i64 = client
        .query_one(
            "SELECT count(DISTINCT action) FROM staff_audit_log
             WHERE result = 'done' AND action IN ('privacy.hold', 'privacy.hold_review',
                   'privacy.hold_release', 'retention.approve', 'retention.change')",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(recorded, 5);
}

/// One decision for many removals covers what the person saw, and nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn staff_approve_only_the_bot_removals_they_were_shown() {
    std::env::set_var("JWT_SECRET", "privacy-admin-integration-secret");
    std::env::set_var("AUTH_ALLOW_LEGACY_HS256", "true");
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash, universe_id, is_bot) VALUES
                (920, 'RemovalAdmin', 'removal-admin@example.test', '!test!', 1, FALSE),
                (921, 'One [BOT]', 'bot-one@example.test', '!test!', 1, TRUE),
                (922, 'Two [BOT]', 'bot-two@example.test', '!test!', 1, TRUE),
                (923, 'Three [BOT]', 'bot-three@example.test', '!test!', 1, TRUE),
                (924, 'Late [BOT]', 'bot-late@example.test', '!test!', 1, TRUE),
                (925, 'Person', 'person@example.test', '!test!', 1, FALSE),
                (926, 'OtherAdmin', 'other-admin@example.test', '!test!', 1, FALSE)",
        )
        .await
        .unwrap();
    let database = db.database();
    let removal = |user_id: i32| PrivacyRequestCreateInput {
        request_source: "bot_removal".to_string(),
        ..privacy_request(1, user_id, &format!("bot-removal-{user_id}"))
    };
    let mut made = std::collections::HashMap::new();
    for bot in [920, 921, 922, 923] {
        let request = database.create_privacy_request(removal(bot)).await.unwrap();
        made.insert(bot, request);
    }
    // People who are to be deleted, called the removal of a bot: 920 is the admin,
    // since no bot can be staff.
    let person = database.create_privacy_request(removal(925)).await.unwrap();
    db.grant_staff_role(920, "superadmin").await;
    db.grant_staff_role(926, "superadmin").await;
    let staff = token(&database, 920, 8).await;
    db.open_staff_session(&session_id(8)).await;
    let app = privacy::router(AppState::new(database.clone()));
    let send = |method: Method, path: &str, body: Option<Value>| {
        let (app, staff) = (app.clone(), staff.clone());
        let uri = format!("/api/admin/privacy/{path}");
        async move { call(app, method, &uri, Some(&staff), body).await }
    };

    let (status, shown) = send(Method::GET, "bot-removals", None).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let shown = &shown["data"];
    assert_eq!(shown["total"], 3, "{shown}");
    let listed = shown["removals"].as_array().unwrap();
    let names: Vec<_> = listed.iter().map(|one| &one["username"]).collect();
    assert_eq!(names, ["One [BOT]", "Two [BOT]", "Three [BOT]"]);
    let mut chosen: Vec<Value> = listed
        .iter()
        .map(|one| json!({"shardId": one["shardId"], "id": one["id"], "version": one["version"]}))
        .collect();

    // After the list was read: one more arrives, and one is put on hold.
    let late = database.create_privacy_request(removal(924)).await.unwrap();
    let held = &made[&922];
    let (status, _) = send(
        Method::POST,
        &format!("requests/{}/decisions", held.id),
        Some(
            json!({"decision": "apply_legal_hold", "reasonCode": "legal_claim",
                    "expectedVersion": held.version}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let own = &made[&920];
    for one in [own, &person] {
        chosen.push(json!({"shardId": "shard-1", "id": one.id, "version": one.version}));
    }
    let approval = json!({"reasonCode": "clean_up", "requests": chosen});
    let (status, answer) = send(
        Method::POST,
        "bot-removals/approval",
        Some(approval.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["data"],
        json!({
            "approved": [made[&921].id, made[&923].id],
            "refused": [
                {"id": held.id, "code": "privacy_request_conflict"},
                {"id": own.id, "code": "privacy_own_request"},
                {"id": person.id, "code": "privacy_request_not_found"},
            ],
        })
    );
    let decided = |user_id: i32| {
        let client = &client;
        async move {
            client
                .query_one(
                    "SELECT COUNT(*) FROM privacy_admin_decisions
                     WHERE user_id = $1 AND decision = 'approve'",
                    &[&user_id],
                )
                .await
                .unwrap()
                .get::<_, i64>(0)
        }
    };
    for (user_id, times) in [(920, 0), (921, 1), (922, 0), (923, 1), (924, 0), (925, 0)] {
        assert_eq!(decided(user_id).await, times, "{user_id}");
    }
    let logged: i64 = client
        .query_one(
            "SELECT COUNT(*) FROM staff_audit_log WHERE actor_user_id = 920
               AND result = 'refused' AND refusal = 'privacy_own_request'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(logged, 1);

    // Again, as after a lost answer: nothing twice, and each says so.
    let (status, again) = send(Method::POST, "bot-removals/approval", Some(approval)).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["data"]["approved"], json!([]));
    assert_eq!(again["data"]["refused"].as_array().unwrap().len(), 5);

    let (_, left) = send(Method::GET, "bot-removals", None).await;
    assert_eq!(left["data"]["total"], 1, "{left}");
    assert_eq!(left["data"]["removals"][0]["id"], late.id);

    let one = json!({"shardId": "shard-1", "id": late.id, "version": late.version});
    for wrong in [
        json!({"reasonCode": "clean_up", "requests": []}),
        json!({"reasonCode": "clean_up", "requests": [one, one]}),
        json!({"reasonCode": "clean_up", "requests": vec![one.clone(); 501]}),
        json!({"reasonCode": "", "requests": [one]}),
    ] {
        let (status, answer) = send(Method::POST, "bot-removals/approval", Some(wrong)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    }
    assert_eq!(decided(924).await, 0);
}
