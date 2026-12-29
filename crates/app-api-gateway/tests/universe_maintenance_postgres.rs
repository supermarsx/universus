//! Maintenance stops every route of play, not only the map (UNI-006), and a
//! universe that is closed or in maintenance takes no new players (UNI-005).

#[path = "support/signed_in.rs"]
mod signed_in;

use app_api_gateway::authorization::{ActorPolicy, ROUTE_AUTHORIZATION};
use axum::http::StatusCode;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};

const PASSWORD: &str = "CorrectHorse1";

/// Somebody without an account; the token is of no use to these routes.
fn visitor() -> Actor {
    Actor {
        id: 0,
        token: "none".to_string(),
    }
}

fn registration(name: &str, universe_id: Option<i64>) -> Value {
    let mut body = platform_testkit::sign_up_body(name, &format!("{name}@example.com"), PASSWORD);
    if let Some(universe_id) = universe_id {
        body["universeId"] = universe_id.into();
    }
    body
}

#[tokio::test]
async fn maintenance_blocks_play_and_not_staff_or_account_routes() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let admin = sign_in(&db, "Admin", "superadmin").await;
    let ada = sign_in(&db, "Ada", "player").await;
    let start = "/api/universe/1/maintenance/start";
    let (status, _) = call(&app, "POST", start, &admin, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    for (method, uri) in [
        ("GET", "/api/planets"),
        ("GET", "/api/notifications"),
        ("GET", "/api/galaxy"),
        ("GET", "/api/research"),
        ("POST", "/api/fleet/send"),
        ("POST", "/api/planets/1/build"),
        ("PUT", "/api/account/vacation/schedule"),
        ("POST", "/api/account/vacation/start"),
    ] {
        let body = (method == "POST").then(|| json!({}));
        let (status, answer) = call(&app, method, uri, &ada, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}: {answer}");
        assert_eq!(answer["code"], "universe_maintenance", "{uri}");
        if method == "GET" {
            let (status, answer) = call(&app, method, uri, &admin, None).await;
            assert_eq!(status, StatusCode::OK, "{uri}: {answer}");
        }
    }
    for uri in [
        "/api/universe",
        "/api/auth/me",
        "/api/auth/sessions",
        "/api/auth/conditions",
        "/api/auth/oauth/links",
        "/api/users/me",
        "/api/privacy/requests",
        "/api/privacy/consents",
        "/api/mcp/tokens",
    ] {
        let (status, body) = call(&app, "GET", uri, &ada, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    }

    for (uri, body) in [
        (
            "/api/auth/terms",
            json!({"acceptTerms": true, "confirmAge": true}),
        ),
        ("/api/auth/email/verification", json!({})),
    ] {
        let (status, answer) = call(&app, "POST", uri, &ada, Some(body)).await;
        assert!(status.is_success(), "{uri}: {answer}");
    }

    // Nobody signs up, but those who have an account sign in and out.
    let register = "/api/auth/register";
    for (wanted, code) in [
        (Some(1), "universe_maintenance"),
        (None, "no_universe_open"),
    ] {
        let body = Some(registration("Late", wanted));
        let (status, answer) = call(&app, "POST", register, &visitor(), body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["code"], code, "{answer}");
    }
    let stop = "/api/universe/1/maintenance/stop";
    let (status, _) = call(&app, "POST", stop, &admin, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let body = Some(registration("Bea", Some(1)));
    let (status, answer) = call(&app, "POST", register, &visitor(), body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    call(&app, "POST", start, &admin, Some(json!({}))).await;
    let login = json!({"email": "bea@example.com", "password": PASSWORD});
    let (status, answer) = call(&app, "POST", "/api/auth/login", &visitor(), Some(login)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, _) = call(&app, "POST", "/api/auth/logout", &ada, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, "GET", "/api/auth/me", &ada, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_player_chooses_the_universe_and_a_closed_one_refuses() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let sql = db.client().await;
    let open: i64 = sql
        .query_one(
            "INSERT INTO universes (name, speed, registration_open, state)
             VALUES ('Andromeda', 1, TRUE, 'online') RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    sql.execute(
        "UPDATE universes SET registration_open = FALSE WHERE id = 1",
        &[],
    )
    .await
    .unwrap();
    let register = |name: &'static str, wanted| {
        let app = app.clone();
        async move {
            let (app, visitor) = (&app, &visitor());
            let send = move |body| call(app, "POST", "/api/auth/register", visitor, Some(body));
            platform_testkit::solving_challenges(registration(name, wanted), send).await
        }
    };
    let (status, answer) = register("Refused", Some(1)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["code"], "registration_closed", "{answer}");
    assert_eq!(answer["success"], false);
    let (status, answer) = register("Refused", Some(4_711)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(answer["code"], "universe_unknown", "{answer}");
    for (name, wanted) in [("Chosen", Some(open)), ("First", None)] {
        let (status, answer) = register(name, wanted).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let universe: i64 = sql
            .query_one(
                "SELECT universe_id FROM users WHERE username = $1",
                &[&name],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(universe, open);
    }
    let (status, answer) = register("chosen", Some(open)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(answer["code"], "account_exists", "{answer}");

    // Every place for a home is taken.
    sql.batch_execute(&format!(
        "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
         SELECT (SELECT id FROM users WHERE username = 'Chosen'), {open}, 'Taken',
                galaxy, system, position
         FROM generate_series(1, 9) AS galaxy, generate_series(1, 499) AS system,
              generate_series(4, 12) AS position
         ON CONFLICT DO NOTHING;
         -- One address may sign up five times an hour.
         DELETE FROM auth_login_throttles"
    ))
    .await
    .unwrap();
    let (status, answer) = register("Refused", Some(open)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(answer["code"], "universe_full", "{answer}");
    let refused = "SELECT COUNT(*) FROM users WHERE username = 'Refused'";
    assert_eq!(
        sql.query_one(refused, &[]).await.unwrap().get::<_, i64>(0),
        0
    );
}

#[tokio::test]
async fn every_state_that_stops_play_has_its_code() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let sql = db.client().await;
    for (state, expected, code) in [
        ("creating", StatusCode::FORBIDDEN, "universe_not_open"),
        ("closed", StatusCode::FORBIDDEN, "universe_closed"),
        (
            "maintenance",
            StatusCode::SERVICE_UNAVAILABLE,
            "universe_maintenance",
        ),
    ] {
        sql.execute(
            "UPDATE universes SET state = $1::TEXT,
                    maintenance_started_at = CASE WHEN $1::TEXT = 'maintenance' THEN now() END
             WHERE id = 1",
            &[&state],
        )
        .await
        .unwrap();
        let (status, answer) = call(&app, "GET", "/api/planets", &ada, None).await;
        assert_eq!(status, expected, "{state}: {answer}");
        assert_eq!(answer["code"], code, "{state}");
    }
}

/// Every route of play there is, so that a new one cannot be forgotten. A player
/// is refused before the route looks at anything.
#[tokio::test]
async fn no_route_of_play_is_open_while_the_universe_is_not() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let sql = db.client().await;
    let routes: Vec<_> = ROUTE_AUTHORIZATION
        .iter()
        .filter(|rule| {
            rule.policy == ActorPolicy::Player
                || matches!(rule.policy, ActorPolicy::SelfOrAdminPath { .. })
        })
        // Signing in and out, privacy requests, the list that shows the state,
        // the access of apps, membership billing and the account itself.
        .filter(|rule| {
            ![
                "/api/auth/",
                "/api/funding",
                "/api/mcp/tokens",
                "/api/privacy/",
                "/api/universe",
            ]
            .iter()
            .any(|open| rule.path.starts_with(open))
                && rule.path != "/api/users/me"
        })
        .collect();
    for part in [
        "/api/moons",
        "/api/marketplace/",
        "/api/messages",
        "/api/missiles",
        "/api/player-blocks",
        "/api/player-reports",
        "/api/alliance/treasury/",
        "/api/planets/:planet_id/abandon",
    ] {
        assert!(
            routes.iter().any(|rule| rule.path.starts_with(part)),
            "{part}"
        );
    }
    for (state, expected, code) in [
        ("closed", StatusCode::FORBIDDEN, "universe_closed"),
        (
            "maintenance",
            StatusCode::SERVICE_UNAVAILABLE,
            "universe_maintenance",
        ),
    ] {
        sql.execute(
            "UPDATE universes SET state = $1::TEXT,
                    maintenance_started_at = CASE WHEN $1::TEXT = 'maintenance' THEN now() END
             WHERE id = 1",
            &[&state],
        )
        .await
        .unwrap();
        for rule in &routes {
            let uri = rule
                .path
                .split('/')
                .map(|segment| match segment {
                    ":user_id" => ada.id.to_string(),
                    segment if segment.starts_with(':') => "1".to_string(),
                    segment => segment.to_string(),
                })
                .collect::<Vec<_>>()
                .join("/");
            let body = (rule.method != "GET").then(|| json!({}));
            let (status, answer) = call(&app, rule.method, &uri, &ada, body).await;
            assert_eq!(status, expected, "{} {uri}: {answer}", rule.method);
            assert_eq!(answer["code"], code, "{} {uri}", rule.method);
        }
    }
}

#[tokio::test]
async fn registration_rules_are_effective_public_gameplay_values_only() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    db.client()
        .await
        .batch_execute(
            r#"UPDATE universes SET fleet_speed_multiplier_milli=1250, description=E'Explore\nArgo & beyond',
                   game_settings = game_settings || '{"research.time_multiplier":"0.75",
                   "resources.starting_metal":"750","admin.private":"hidden-token"}'::jsonb
               WHERE id=1;
               UPDATE config_parameters SET is_public=FALSE WHERE parameter_key='fleet.cargo_multiplier';"#,
        )
        .await
        .unwrap();
    for path in ["/api/universe", "/api/universe/1"] {
        let (status, body) = call(&app, "GET", path, &visitor(), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let world = if path.ends_with('1') {
            &body["data"]
        } else {
            &body["data"][0]
        };
        let rules = &world["rules"];
        assert_eq!(world["description"], "Explore\nArgo & beyond");
        assert_eq!(world["fleetFactor"], 1.25);
        assert_eq!(rules["research.time_multiplier"], 0.75);
        assert_eq!(rules["resources.starting_metal"], 750);
        assert!(rules["resources.production_multiplier"].is_number());
        assert!(rules["combat.rapid_fire_enabled"].is_boolean());
        assert!(rules.get("fleet.cargo_multiplier").is_none());
        assert!(rules.get("admin.private").is_none());
        assert!(world.get("seed").is_none());
        assert!(!world.to_string().contains("hidden-token"));
    }
}

#[tokio::test]
async fn weekly_play_hours_gate_login_and_sessions_but_leave_account_rights_open() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let staff = sign_in(&db, "Boss", "superadmin").await;
    let actor = visitor();
    let sql = db.client().await;
    let row = sql
        .query_one(
            "SELECT extract(isodow FROM day)::int,
                extract(epoch FROM (day + time '08:15') AT TIME ZONE 'UTC')::bigint
         FROM (SELECT (statement_timestamp() AT TIME ZONE 'UTC')::date + 3 AS day) d",
            &[],
        )
        .await
        .unwrap();
    let day: i32 = row.get(0);
    let next: i64 = row.get(1);
    let schedule =
        json!({"timeZone":"UTC","windows":[{"days":[day],"start":"08:15","end":"10:30"}]});
    sql.execute(
        "UPDATE universes SET play_hours=$1 WHERE id=1",
        &[&schedule],
    )
    .await
    .unwrap();
    let (status, summary) = call(&app, "GET", "/api/universe", &actor, None).await;
    assert_eq!(status, StatusCode::OK);
    let world = &summary["data"][0];
    assert_eq!(world["playHours"], schedule);
    assert_eq!(world["nextOpenAt"], next);
    assert_eq!(world["registrationOpen"], true);

    let send = |body| call(&app, "POST", "/api/auth/register", &actor, Some(body));
    let (status, answer) =
        platform_testkit::solving_challenges(registration("Orbit", Some(1)), send).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["data"]["registered"], true);
    assert!(answer["data"].get("sessionId").is_none());
    assert_eq!(answer["data"]["nextOpenAt"], next);
    assert!(answer["data"].get("token").is_none());
    assert!(answer["data"].get("refreshToken").is_none());
    let login = json!({"email":"orbit@example.com","password":PASSWORD});
    for (method, path, user, body) in [
        ("POST", "/api/auth/login", &actor, Some(login.clone())),
        ("GET", "/api/planets", &ada, None),
        ("GET", "/api/galaxy", &ada, None),
        ("POST", "/api/fleet/send", &ada, Some(json!({}))),
    ] {
        let (status, answer) = call(&app, method, path, user, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(answer["code"], "universe_outside_hours", "{path}");
        assert_eq!(answer["nextOpenAt"], next, "{path}");
    }
    let count: i64 = sql
        .query_one(
            "SELECT COUNT(*) FROM auth_sessions AS s JOIN users AS u ON u.id=s.user_id
             WHERE u.username='Orbit'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(count, 0);
    for path in [
        "/api/auth/me",
        "/api/auth/sessions",
        "/api/privacy/requests",
        "/api/privacy/consents",
        "/api/funding",
    ] {
        let (status, _) = call(&app, "GET", path, &ada, None).await;
        assert_eq!(status, StatusCode::OK, "{path}");
    }
    assert_eq!(
        call(&app, "GET", "/api/planets", &staff, None).await.0,
        StatusCode::FORBIDDEN
    );

    // Reopen with an active schedule, keeping the original session alive.
    let all_day = json!({"timeZone":"UTC","windows":[{"days":[1,2,3,4,5,6,7],"start":"00:00","end":"24:00"}]});
    sql.execute("UPDATE universes SET play_hours=$1 WHERE id=1", &[&all_day])
        .await
        .unwrap();
    assert_eq!(
        call(&app, "GET", "/api/planets", &ada, None).await.0,
        StatusCode::OK
    );
    let (status, answer) = call(&app, "POST", "/api/auth/login", &actor, Some(login)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(answer["data"]["sessionId"].is_string());
}

#[tokio::test]
async fn preregistration_reserves_an_account_without_a_play_session() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let ada = sign_in(&db, "Ada", "player").await;
    let sql = db.client().await;
    let token = platform_auth::generate_opaque_refresh_token();
    let digest = platform_auth::refresh_token_digest(&token).to_vec();
    let launch:i64=sql.query_one("UPDATE universes SET launch_at=date_trunc('second',now())+INTERVAL '1 hour', preregistration_open=TRUE,
        invitation_only=TRUE,show_selector_when_single=FALSE WHERE id=1 RETURNING EXTRACT(EPOCH FROM launch_at)::BIGINT",&[]).await.unwrap().get(0);
    sql.execute("INSERT INTO universe_invitations(universe_id,expires_at,max_uses,token_hash) VALUES(1,now()+INTERVAL '1 day',1,$1)",&[&digest]).await.unwrap();
    let (status, summary) = call(&app, "GET", "/api/universe", &visitor(), None).await;
    assert_eq!(status, StatusCode::OK);
    let row = &summary["data"][0];
    assert_eq!(row["launchAt"], launch);
    for flag in [
        "registrationOpen",
        "preregistrationOpen",
        "invitationOnly",
        "launchPending",
    ] {
        assert_eq!(row[flag], true, "{row}");
    }
    assert_eq!(row["showSelectorWhenSingle"], false);
    assert!(!summary.to_string().contains(&token));
    let (status, answer) = call(&app, "GET", "/api/planets", &ada, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(answer["code"], "universe_not_open");
    let actor = visitor();
    let send = |body| call(&app, "POST", "/api/auth/register", &actor, Some(body));
    let mut form = registration("Reserve", Some(1));
    let (status, answer) = platform_testkit::solving_challenges(form.clone(), send).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["code"], "invitation_invalid");
    form["invitationToken"] = token.into();
    let (status, answer) = platform_testkit::solving_challenges(form, send).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["preregistered"], true);
    assert_eq!(answer["data"]["launchAt"], launch);
    assert!(answer["data"].get("token").is_none());
    assert!(answer["data"].get("refreshToken").is_none());
    let login = json!({"email":"reserve@example.com","password":PASSWORD});
    let (status, answer) = call(&app, "POST", "/api/auth/login", &actor, Some(login.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["code"], "universe_not_open");
    sql.execute(
        "UPDATE universes SET launch_at=now()-INTERVAL '1 second' WHERE id=1",
        &[],
    )
    .await
    .unwrap();
    let (status, answer) = call(&app, "POST", "/api/auth/login", &actor, Some(login)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, _) = call(&app, "GET", "/api/planets", &ada, None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn registration_review_is_required_even_after_launch() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let sql = db.client().await;
    sql.execute(
        "UPDATE universes SET approval_required=true,signup_announcement='Opening soon' WHERE id=1",
        &[],
    )
    .await
    .unwrap();
    let actor = visitor();
    let send = |body| call(&app, "POST", "/api/auth/register", &actor, Some(body));
    let (status, answer) =
        platform_testkit::solving_challenges(registration("Queued", Some(1)), send).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["approvalPending"], true);
    assert!(answer["data"].get("token").is_none());
    let login = json!({"email":"queued@example.com","password":PASSWORD});
    let (_, answer) = call(&app, "POST", "/api/auth/login", &actor, Some(login.clone())).await;
    assert_eq!(answer["code"], "registration_pending", "{answer}");
    sql.execute(
        "UPDATE users SET registration_review='approved' WHERE username='Queued'",
        &[],
    )
    .await
    .unwrap();
    let (status, answer) = call(&app, "POST", "/api/auth/login", &actor, Some(login)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}
