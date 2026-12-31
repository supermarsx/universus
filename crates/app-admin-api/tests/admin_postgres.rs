//! What staff can do to the game, over HTTP and a real database: every change
//! happens, is refused where it must be, and is on record.

use std::collections::BTreeMap;

use app_admin_api::state::AppState;
use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::authorization::ROUTE_AUTHORIZATION;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use platform_db::{
    AccountCreateInput, AuthSessionCreateInput, Database, FleetLaunchInput, FleetSourceKind,
    RuleBan, StaffError,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;
use tower::ServiceExt;

struct Account {
    id: i32,
    planet_id: i32,
    session: String,
    token: String,
}

struct Site {
    db: TestDatabase,
    database: Database,
    sql: Client,
    admin: Router,
    game: Router,
}

fn new_session(user_id: i32, session: &str) -> AuthSessionCreateInput {
    AuthSessionCreateInput {
        account_id: user_id.to_string(),
        session_id: session.to_string(),
        family_id: platform_auth::generate_secure_id(),
        refresh_token_digest: platform_auth::refresh_token_digest(session).to_vec(),
        refresh_expiry_seconds: 86_400,
        max_active_sessions: 5,
        device_label: Some("Test".to_string()),
        ip_digest: None,
        user_agent_digest: None,
        account_throttle_digest: vec![1; 32],
    }
}

impl Site {
    async fn open() -> Self {
        // The cause of a 503 is in the log only.
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        Self::on(TestDatabase::create().await).await
    }

    async fn on(db: TestDatabase) -> Self {
        let database = db.database();
        Self {
            sql: db.client().await,
            admin: app_admin_api::build_router(AppState::new(database.clone())),
            game: app_api_gateway::routes::build_router_with_dependencies(
                "app-api-gateway",
                Some(database.clone()),
                AccountRepository::from_environment(Some(database.clone())),
            ),
            database,
            db,
        }
    }

    async fn player(&self, name: &str) -> Account {
        let account = self
            .database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{}@example.test", name.to_lowercase()),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
        self.sign_in(account.id.parse().unwrap()).await
    }

    async fn sign_in(&self, id: i32) -> Account {
        let session = platform_auth::generate_secure_id();
        let issue = self
            .database
            .create_auth_session(new_session(id, &session))
            .await
            .unwrap();
        let token = platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            "player",
            Some(issue.principal.universe_id),
            &session,
            issue.principal.auth_epoch,
        )
        .unwrap();
        Account {
            id,
            planet_id: self
                .number(&format!(
                    "SELECT MIN(id)::BIGINT FROM planets WHERE user_id = {id}"
                ))
                .await as i32,
            session,
            token,
        }
    }

    async fn staff(&self, name: &str, role: &str) -> Account {
        let player = self.player(name).await;
        // A role ends older sessions.
        self.db.grant_staff_role(player.id, role).await;
        let account = self.sign_in(player.id).await;
        self.db.open_staff_session(&account.session).await;
        account
    }

    async fn number(&self, sql: &str) -> i64 {
        self.sql.query_one(sql, &[]).await.unwrap().get(0)
    }

    async fn run(&self, sql: &str) {
        self.sql.batch_execute(sql).await.unwrap();
    }

    async fn request(
        router: &Router,
        route: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let (method, path) = route.split_once(' ').unwrap();
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let bytes = hyper::body::to_bytes(body).await.unwrap();
        (parts.status, parts.headers, bytes.to_vec())
    }

    async fn call(&self, route: &str, account: &Account, body: Option<Value>) -> (u16, Value) {
        let (status, _, bytes) = Self::request(&self.admin, route, &account.token, body).await;
        (
            status.as_u16(),
            serde_json::from_slice(&bytes).unwrap_or_default(),
        )
    }

    async fn read(&self, path: &str, account: &Account) -> Value {
        let (status, body) = self.call(&format!("GET {path}"), account, None).await;
        assert_eq!(status, 200, "{path}: {body}");
        body["data"].clone()
    }

    /// A change that must work.
    async fn change(&self, route: &str, account: &Account, body: Value) -> Value {
        let (status, answer) = self.call(route, account, Some(command(body))).await;
        assert_eq!(status, 200, "{route}: {answer}");
        answer["data"].clone()
    }

    /// The code of a change that must not.
    async fn refused(&self, route: &str, account: &Account, body: Value) -> String {
        let (status, answer) = self.call(route, account, Some(command(body))).await;
        assert_ne!(status, 200, "{route}: {answer}");
        format!("{status} {}", answer["error"].as_str().unwrap_or_default())
    }

    /// The latest entry of the audit log.
    async fn audited(&self) -> Audited {
        let row = self
            .sql
            .query_one(
                "SELECT action, actor_user_id, target_type, target_id, reason, before_state,
                        after_state, result, refusal
                 FROM staff_audit_log ORDER BY id DESC LIMIT 1",
                &[],
            )
            .await
            .unwrap();
        Audited {
            action: row.get(0),
            actor: row.get(1),
            target: format!(
                "{}:{}",
                row.get::<_, Option<String>>(2).unwrap_or_default(),
                row.get::<_, Option<String>>(3).unwrap_or_default()
            ),
            reason: row.get(4),
            before: row.get::<_, Option<Value>>(5).unwrap_or_default(),
            after: row.get::<_, Option<Value>>(6).unwrap_or_default(),
            result: row.get(7),
            refusal: row.get(8),
        }
    }

    async fn notices(&self, user_id: i32) -> Vec<String> {
        self.sql
            .query(
                "SELECT metadata->>'event' FROM notifications
                 WHERE user_id = $1 AND metadata ? 'event' ORDER BY id",
                &[&user_id],
            )
            .await
            .unwrap()
            .iter()
            .filter_map(|row| row.get(0))
            .collect()
    }

    /// Sends ships from one planet to another.
    async fn launch(&self, from: &Account, to: &Account) -> i32 {
        self.load(from).await;
        self.try_launch(from, to).await.unwrap()
    }

    async fn load(&self, from: &Account) {
        self.run(&format!(
            "INSERT INTO research (user_id) VALUES ({}) ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 10;
             UPDATE planets SET small_cargo = 50, deuterium = 1000000 WHERE id = {}",
            from.id, from.planet_id
        ))
        .await;
    }

    async fn try_launch(&self, from: &Account, to: &Account) -> Result<i32, String> {
        let place = self
            .sql
            .query_one(
                "SELECT galaxy, system, position FROM planets WHERE id = $1",
                &[&to.planet_id],
            )
            .await
            .unwrap();
        self.database
            .launch_fleet(FleetLaunchInput {
                user_id: from.id.to_string(),
                universe_id: 1,
                command_id: platform_auth::generate_secure_id()[..20].to_string(),
                mission_type: "transport".to_string(),
                source_kind: FleetSourceKind::Planet,
                origin_planet_id: from.planet_id.to_string(),
                origin_moon_id: None,
                target_kind: "planet".to_string(),
                target_galaxy: place.get(0),
                target_system: place.get(1),
                target_position: place.get(2),
                acs_group_id: None,
                ships: BTreeMap::from([("small_cargo".to_string(), 5)]),
                cargo_metal: 100,
                cargo_crystal: 0,
                cargo_deuterium: 0,
                speed_percent: 100,
                hold_seconds: 0,
            })
            .await
            .map(|launched| launched.mission.id.parse().unwrap())
            .map_err(|error| format!("{error:?}"))
    }

    /// A reported player name.
    async fn case_about(&self, accused: &Account, reporter: &Account) -> i64 {
        self.sql
            .query_one(
                "WITH opened AS (
                    INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
                    VALUES (1, 'player_name', $1::INTEGER, $1) RETURNING id
                 )
                 INSERT INTO moderation_reports (case_id, reporter_id, reason, reported_text)
                 SELECT id, $2, 'insult', 'the name' FROM opened RETURNING case_id",
                &[&accused.id, &reporter.id],
            )
            .await
            .unwrap()
            .get(0)
    }
}

#[derive(Debug)]
struct Audited {
    action: String,
    actor: Option<i32>,
    target: String,
    reason: Option<String>,
    before: Value,
    after: Value,
    result: String,
    refusal: Option<String>,
}

/// With a new number and a reason, unless the body has its own.
fn command(mut body: Value) -> Value {
    if body.get("commandId").is_none() {
        body["commandId"] = platform_auth::generate_secure_id()[..24].into();
    }
    if body.get("reason").is_none() {
        body["reason"] = "Testing".into();
    }
    body
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[tokio::test(flavor = "multi_thread")]
async fn act_002_a_ban_ends_sessions_stops_play_and_ends_by_itself() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let route = format!("POST /api/admin/users/{}/block", ada.id);
    assert_eq!(
        site.refused(&route, &boss, json!({})).await,
        "400 input",
        "for good has to be said"
    );
    assert_eq!(
        site.refused(&route, &boss, json!({"endsAtUnix": now() - 5}))
            .await,
        "400 ends_at"
    );
    let ends = now() + 3600;
    let answer = site
        .change(&route, &boss, json!({"endsAtUnix": ends}))
        .await;
    assert_eq!(answer["endsAtUnix"], ends);
    let entry = site.audited().await;
    assert_eq!(
        (entry.action.as_str(), entry.actor, entry.target),
        ("player.ban", Some(boss.id), format!("player:{}", ada.id))
    );
    assert_eq!(entry.reason.as_deref(), Some("Testing"));
    assert_eq!(entry.before["banned"], false);
    assert_eq!(entry.after["banned"], true);

    // Her session is over, and neither a password nor a provider gives a new one.
    let (status, _, _) = Site::request(&site.game, "GET /api/users/me", &ada.token, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let account = site
        .database
        .account_by_normalized_email("ada@example.test")
        .await
        .unwrap()
        .unwrap();
    assert!(account.is_banned);
    let again = new_session(ada.id, &platform_auth::generate_secure_id());
    assert!(site.database.create_auth_session(again).await.is_err());
    let notice = site
        .database
        .active_ban(&ada.id.to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (notice.reason.as_str(), notice.ends_at_unix),
        ("Testing", Some(ends))
    );
    // Signing in says why and until when, to the owner only.
    let hash = platform_auth::hash_password("CorrectHorse1").unwrap();
    site.sql
        .execute(
            "UPDATE users SET password_hash = $1 WHERE id = $2",
            &[&hash, &ada.id],
        )
        .await
        .unwrap();
    for (password, expected) in [("CorrectHorse1", 403), ("WrongHorse1", 401)] {
        let body = json!({"email": "ada@example.test", "password": password});
        let (status, _, body) =
            Site::request(&site.game, "POST /api/auth/login", "none", Some(body)).await;
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status.as_u16(), expected, "{body}");
        if expected == 403 {
            assert_eq!(body["code"], "account_banned");
            assert_eq!(body["reason"], "Testing");
            assert_eq!(body["endsAtUnix"], ends);
        } else {
            assert!(!body.to_string().contains("ban"), "{body}");
        }
    }
    // The planets are at rest (ACT-004).
    let resting = format!(
        "SELECT COUNT(*) FROM users WHERE id = {} AND vacation_mode",
        ada.id
    );
    let rests = site.number(&resting).await;

    // Its time is over, and no scheduler runs. The provider path comes first.
    site.run("UPDATE account_suspensions SET suspended_at = now() - INTERVAL '2 hours', expires_at = now() - INTERVAL '1 hour'").await;
    let again = new_session(ada.id, &platform_auth::generate_secure_id());
    site.database.create_auth_session(again).await.unwrap();
    assert!(site
        .database
        .active_ban(&ada.id.to_string())
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        site.number("SELECT COUNT(*) FROM account_suspensions WHERE ended_by = 'time'")
            .await,
        1
    );
    assert_eq!(site.number(&resting).await, 0, "resting before: {rests}");

    // The same by the address, as the password route reads it.
    site.change(&route, &boss, json!({"endsAtUnix": ends}))
        .await;
    site.run("UPDATE account_suspensions SET suspended_at = now() - INTERVAL '2 hours', expires_at = now() - INTERVAL '1 hour' WHERE is_active").await;
    let account = site
        .database
        .account_by_normalized_email("ada@example.test")
        .await
        .unwrap()
        .unwrap();
    assert!(!account.is_banned);

    // For good, and lifted.
    site.change(&route, &boss, json!({"endsAtUnix": null}))
        .await;
    let lift = format!("POST /api/admin/users/{}/unblock", ada.id);
    site.change(&lift, &boss, json!({})).await;
    assert_eq!(site.audited().await.action, "player.unban");
    assert_eq!(
        site.refused(&lift, &boss, json!({})).await,
        "409 not_banned"
    );
    site.sign_in(ada.id).await;
    let told = site.notices(ada.id).await;
    assert!(told.contains(&"account_banned".to_string()), "{told:?}");
    assert!(told.contains(&"account_unbanned".to_string()), "{told:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn act_004_a_banned_player_produces_nothing() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    site.run(&format!(
        "UPDATE planets SET metal_mine = 10, solar_plant = 20, metal = 0,
                last_resource_update = now() WHERE id = {}",
        ada.planet_id
    ))
    .await;
    let block = format!("POST /api/admin/users/{}/block", ada.id);
    site.change(&block, &boss, json!({"endsAtUnix": null}))
        .await;
    let metal = format!(
        "SELECT metal::BIGINT FROM planets WHERE id = {}",
        ada.planet_id
    );
    let before = site.number(&metal).await;
    // Ten hours of the ban go by.
    site.run(&format!(
        "UPDATE planets SET last_resource_update = last_resource_update - INTERVAL '10 hours'
         WHERE id = {};
         UPDATE account_suspensions SET suspended_at = suspended_at - INTERVAL '10 hours'",
        ada.planet_id
    ))
    .await;
    let lift = format!("POST /api/admin/users/{}/unblock", ada.id);
    site.change(&lift, &boss, json!({})).await;
    let token = site.sign_in(ada.id).await;
    let path = format!("GET /api/planets/{}/resources", ada.planet_id);
    let (status, _, _) = Site::request(&site.game, &path, &token.token, None).await;
    assert_eq!(status, StatusCode::OK);
    let after = site.number(&metal).await;
    assert!(
        after - before < 20,
        "produced {} while banned",
        after - before
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn administrators_can_adjust_their_own_resources_but_not_block_themselves_or_peers() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let other_boss = site.staff("OtherBoss", "superadmin").await;
    let master = site.staff("Master", "game_master").await;
    let second = site.staff("Second", "game_master").await;
    let helper = site.staff("Helper", "mod").await;
    let forever = || json!({"endsAtUnix": null});
    let block = |target: &Account| format!("POST /api/admin/users/{}/block", target.id);
    for (actor, target, expected) in [
        (&boss, &boss, "403 own_account"),
        (&boss, &other_boss, "403 target_outranks"),
        (&master, &boss, "403 target_outranks"),
        (&master, &second, "403 target_outranks"),
        (&helper, &master, "403 permission_denied"),
    ] {
        assert_eq!(
            site.refused(&block(target), actor, forever()).await,
            expected
        );
        let entry = site.audited().await;
        assert_eq!(entry.result, "refused");
        assert!(expected.ends_with(entry.refusal.as_deref().unwrap()));
    }
    let own = json!({"planetId": boss.planet_id, "metal": -5});
    let route = format!("POST /api/admin/users/{}/resources", boss.id);
    site.change(&route, &boss, own).await;
    assert_eq!(
        site.number("SELECT COUNT(*) FROM users WHERE is_banned")
            .await,
        0
    );
    site.change(&block(&master), &boss, forever()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn act_006_holdings_change_once_and_the_player_hears_of_it() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let bob = site.player("Bob").await;
    site.run(&format!(
        "UPDATE planets SET metal = 1000, crystal = 1000, deuterium = 1000, metal_mine = 0,
                crystal_mine = 0, deuterium_synthesizer = 0, last_resource_update = now()
         WHERE id = {}",
        ada.planet_id
    ))
    .await;
    let metal = format!(
        "SELECT metal::BIGINT FROM planets WHERE id = {}",
        ada.planet_id
    );
    let resources = format!("POST /api/admin/users/{}/resources", ada.id);
    let before = site.number(&metal).await;
    let body = command(json!({"planetId": ada.planet_id, "metal": 500, "crystal": -200}));
    // The same request ten times at once.
    let calls = (0..10).map(|_| site.call(&resources, &boss, Some(body.clone())));
    let mut answers = Vec::new();
    for call in futures(calls).await {
        assert_eq!(call.0, 200, "{}", call.1);
        answers.push(call.1);
    }
    answers.dedup();
    assert_eq!(answers.len(), 1);
    let after = site.number(&metal).await;
    assert!((500..520).contains(&(after - before)), "{before} {after}");
    assert_eq!(
        site.number("SELECT COUNT(*) FROM staff_audit_log WHERE action = 'player.resources'")
            .await,
        1
    );
    let entry = site.audited().await;
    assert_eq!(
        entry.after["metal"].as_i64().unwrap() - entry.before["metal"].as_i64().unwrap(),
        500
    );
    let mut other = body.clone();
    other["metal"] = 501.into();
    assert_eq!(
        site.refused(&resources, &boss, other).await,
        "409 command_id_reused"
    );
    for (body, expected) in [
        (
            json!({"planetId": ada.planet_id, "metal": -1_000_000}),
            "409 below_zero",
        ),
        (
            json!({"planetId": bob.planet_id, "metal": 5}),
            "404 not_found",
        ),
        (json!({"metal": 5}), "400 planet_or_moon"),
        (json!({"planetId": ada.planet_id}), "400 nothing_to_change"),
        (
            json!({"planetId": ada.planet_id, "metal": 5, "reason": "  "}),
            "400 reason_required",
        ),
        (json!({"planetId": ada.planet_id, "gold": 5}), "400 input"),
    ] {
        assert_eq!(site.refused(&resources, &boss, body).await, expected);
    }
    assert!(site.number(&metal).await - after < 20);

    let units = format!("POST /api/admin/users/{}/units", ada.id);
    let score = format!(
        "SELECT COALESCE(SUM(total_score), 0)::BIGINT FROM player_scores WHERE user_id = {}",
        ada.id
    );
    let points = site.number(&score).await;
    site.change(
        &units,
        &boss,
        json!({"planetId": ada.planet_id, "units": {"cruiser": 10}}),
    )
    .await;
    let cruisers = format!(
        "SELECT cruiser::BIGINT FROM planets WHERE id = {}",
        ada.planet_id
    );
    assert_eq!(site.number(&cruisers).await, 10);
    let more = site.number(&score).await;
    assert!(more > points, "{more} {points}");
    assert_eq!(
        site.refused(
            &units,
            &boss,
            json!({"planetId": ada.planet_id, "units": {"cruiser": -11}})
        )
        .await,
        "409 below_zero"
    );
    site.change(
        &units,
        &boss,
        json!({"planetId": ada.planet_id, "units": {"cruiser": -10}}),
    )
    .await;
    assert_eq!(site.number(&score).await, points);

    let buildings = format!("POST /api/admin/users/{}/buildings", ada.id);
    let robots = format!(
        "SELECT robotics_factory::BIGINT FROM planets WHERE id = {}",
        ada.planet_id
    );
    for (level, up) in [(4, true), (0, false)] {
        site.change(
            &buildings,
            &boss,
            json!({"planetId": ada.planet_id, "building": "robotics_factory", "level": level}),
        )
        .await;
        assert_eq!(site.number(&robots).await, level);
        assert_eq!(site.number(&score).await > points, up);
    }

    let dark = format!("POST /api/admin/users/{}/dark-matter", ada.id);
    let balance = format!(
        "SELECT dark_matter::BIGINT FROM users WHERE id = {}",
        ada.id
    );
    let start = site.number(&balance).await;
    site.change(&dark, &boss, json!({"amount": 700})).await;
    assert_eq!(site.number(&balance).await, start + 700);
    assert_eq!(
        site.refused(&dark, &boss, json!({"amount": -(start + 701)}))
            .await,
        "409 below_zero"
    );
    assert_eq!(
        site.number(&format!(
            "SELECT balance_after::BIGINT FROM dark_matter_ledger WHERE user_id = {} AND amount = 700",
            ada.id
        ))
        .await,
        start + 700
    );
    let master = site.staff("Master", "game_master").await;
    assert_eq!(
        site.refused(&dark, &master, json!({"amount": 1})).await,
        "403 permission_denied"
    );
    let told = site.notices(ada.id).await;
    for event in [
        "resources_adjusted",
        "units_adjusted",
        "building_adjusted",
        "dark_matter_adjusted",
    ] {
        assert!(told.iter().any(|told| told == event), "{event}: {told:?}");
    }
}

/// Waits for all of them at the same time.
async fn futures<F: std::future::Future>(calls: impl Iterator<Item = F>) -> Vec<F::Output> {
    let mut calls: Vec<_> = calls.map(|call| (Some(Box::pin(call)), None)).collect();
    std::future::poll_fn(|context| {
        let mut waiting = false;
        for (call, answer) in &mut calls {
            if let Some(running) = call {
                match running.as_mut().poll(context) {
                    std::task::Poll::Ready(value) => {
                        *answer = Some(value);
                        *call = None;
                    }
                    std::task::Poll::Pending => waiting = true,
                }
            }
        }
        if waiting {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    calls.into_iter().filter_map(|(_, answer)| answer).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_planet_metadata_is_audited_and_rejects_stale_or_mismatched_updates() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let bob = site.player("Bob").await;
    let route = format!("POST /api/admin/planets/{}/edit", ada.planet_id);
    let read = || async {
        site.sql.query_one(
            "SELECT jsonb_build_object('name',name,'diameter',diameter,'fieldsBase',fields_base,
             'temperatureMin',temperature_min,'temperature',temperature,'planetType',planet_type)
             FROM planets WHERE id = $1", &[&ada.planet_id]
        ).await.unwrap().get::<_, Value>(0)
    };
    let expected = read().await;
    let mut metadata = expected.clone();
    metadata["name"] = json!("Nova Vale");
    metadata["fieldsBase"] = json!(180);
    let mut body = json!({"userId":bob.id,"expected":expected,"metadata":metadata});
    site.refused(&route, &boss, body.clone()).await;
    assert_eq!(read().await, expected);
    body["userId"] = json!(ada.id);
    site.refused(&route, &bob, body.clone()).await;
    site.change(&route, &boss, body.clone()).await;
    assert_eq!(site.audited().await.action, "player.planet");
    assert_eq!(read().await, metadata);
    body["metadata"]["name"] = json!("Old Tab");
    site.refused(&route, &boss, body).await;
    body = json!({"userId":ada.id,"expected":metadata,"metadata":metadata});
    body["metadata"]["fieldsBase"] = json!(-1);
    site.refused(&route, &boss, body).await;
    assert_eq!(read().await, metadata);
}

#[tokio::test(flavor = "multi_thread")]
async fn act_008_and_009_fleets_come_back_and_planets_move() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let bob = site.player("Bob").await;
    let first = site.launch(&ada, &bob).await;
    let move_ada = format!("POST /api/admin/planets/{}/move", ada.planet_id);
    let move_bob = format!("POST /api/admin/planets/{}/move", bob.planet_id);
    let free = json!({"galaxy": 7, "system": 300, "position": 9});
    for route in [&move_ada, &move_bob] {
        assert_eq!(
            site.refused(route, &boss, free.clone()).await,
            "409 fleets_under_way"
        );
    }
    let recall = format!("POST /api/admin/fleets/{first}/recall");
    site.change(&recall, &boss, json!({})).await;
    assert_eq!(site.audited().await.target, format!("fleet:{first}"));
    assert_eq!(
        site.refused(&recall, &boss, json!({})).await,
        "409 fleet_not_outbound"
    );

    // One that keeps failing is listed, tried again, and sent home.
    let stuck = site.launch(&ada, &bob).await;
    let home = format!("POST /api/admin/fleets/{stuck}/send-home");
    assert_eq!(
        site.refused(&home, &boss, json!({})).await,
        "409 fleet_not_stuck"
    );
    assert_eq!(
        site.read("/api/admin/fleets/stuck", &boss).await["fleets"],
        json!([])
    );
    site.run(&format!(
        "UPDATE fleets SET failed_attempts = 2, retry_at = now() + INTERVAL '1 minute'
         WHERE id = {stuck}"
    ))
    .await;
    let listed = site.read("/api/admin/fleets/stuck", &boss).await;
    assert_eq!(listed["fleets"], json!([]));
    assert_eq!(listed["delayed"][0]["fleetId"], stuck);
    assert_eq!(listed["delayed"][0]["failedAttempts"], 2);
    site.run(&format!(
        "UPDATE fleets SET failed_attempts = 5, retry_at = now() + INTERVAL '1 hour'
         WHERE id = {stuck}"
    ))
    .await;
    let listed = site.read("/api/admin/fleets/stuck", &boss).await;
    assert_eq!(listed["fleets"][0]["fleetId"], stuck);
    assert_eq!(listed["fleets"][0]["universeId"], 1);
    let retry = format!("POST /api/admin/fleets/{stuck}/retry");
    site.change(&retry, &boss, json!({})).await;
    assert_eq!(
        site.refused(&retry, &boss, json!({})).await,
        "409 fleet_not_waiting"
    );
    site.change(&home, &boss, json!({})).await;
    assert_eq!(
        site.number("SELECT COUNT(*) FROM fleets WHERE status = 'returning'")
            .await,
        2
    );
    let ships = format!(
        "SELECT (small_cargo + (SELECT COALESCE(SUM(current_count), 0) FROM fleet_mission_ships
                                WHERE fleet_id = {stuck}))::BIGINT FROM planets WHERE id = {}",
        ada.planet_id
    );
    assert_eq!(site.number(&ships).await, 50);
    site.run("UPDATE fleets SET phase_due_at = departed_at WHERE status = 'returning'")
        .await;
    // Launch times are whole seconds, rounded, so up to half a second ahead.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let done = site
        .database
        .process_due_fleet_missions("test", 100, 30)
        .await
        .unwrap();
    assert!(done.errors.is_empty(), "{done:?}");
    assert_eq!(
        site.number(
            "SELECT COUNT(*) FROM fleets WHERE status IN ('outbound', 'holding', 'returning')"
        )
        .await,
        0
    );

    // The planet moves with its moon; the debris stays.
    let moon: i32 = site
        .sql
        .query_one(
            "INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             VALUES ($1, $2, 1, 'Moon', 5000, 1) RETURNING id",
            &[&ada.planet_id, &ada.id],
        )
        .await
        .unwrap()
        .get(0);
    let taken = site
        .sql
        .query_one(
            "SELECT galaxy, system, position FROM planets WHERE id = $1",
            &[&bob.planet_id],
        )
        .await
        .unwrap();
    let taken = json!({"galaxy": taken.get::<_, i32>(0), "system": taken.get::<_, i32>(1),
                       "position": taken.get::<_, i32>(2)});
    assert_eq!(
        site.refused(&move_ada, &boss, taken).await,
        "409 position_taken"
    );
    assert_eq!(
        site.refused(
            &move_ada,
            &boss,
            json!({"galaxy": 7, "system": 300, "position": 99})
        )
        .await,
        "400 position"
    );
    site.change(&move_ada, &boss, free).await;
    let entry = site.audited().await;
    assert_eq!(entry.after["galaxy"], 7);
    assert_ne!(entry.before, entry.after);
    assert_eq!(
        site.number(&format!(
            "SELECT COUNT(*) FROM moons JOIN planets ON planets.id = moons.planet_id
             WHERE moons.id = {moon} AND planets.galaxy = 7 AND planets.system = 300
               AND planets.position = 9"
        ))
        .await,
        1
    );
}

/// Two moves to the same place, and a launch against a move, at the same moment.
#[tokio::test(flavor = "multi_thread")]
async fn act_009_moves_race_with_moves_and_launches() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let bob = site.player("Bob").await;
    let free = || Some(command(json!({"galaxy": 6, "system": 200, "position": 8})));
    let (of_ada, of_bob) = (
        format!("POST /api/admin/planets/{}/move", ada.planet_id),
        format!("POST /api/admin/planets/{}/move", bob.planet_id),
    );
    let (one, two) = tokio::join!(
        site.call(&of_ada, &boss, free()),
        site.call(&of_bob, &boss, free())
    );
    let mut statuses = [one.0, two.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409], "{one:?} {two:?}");

    let mut together = 0;
    for round in 1..=12 {
        let place = Some(command(
            json!({"galaxy": 5, "system": 100 + round, "position": 8}),
        ));
        site.load(&ada).await;
        let (moved, fleet) = tokio::join!(
            site.call(&of_bob, &boss, place),
            site.try_launch(&ada, &bob)
        );
        assert!([200, 409].contains(&moved.0), "{moved:?}");
        // The place was empty, or the planet was held back by the fleet.
        let Ok(fleet) = fleet else { continue };
        together += 1;
        let wrong = site
            .number(&format!(
                "SELECT COUNT(*) FROM fleets JOIN planets ON planets.id = target_planet_id
                 WHERE fleets.id = {fleet}
                   AND (fleets.target_galaxy, fleets.target_system, fleets.target_position)
                       <> (planets.galaxy, planets.system, planets.position)"
            ))
            .await;
        assert_eq!(wrong, 0);
        site.run("UPDATE fleets SET phase_due_at = departed_at")
            .await;
        for _ in 0..2 {
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            site.database
                .process_due_fleet_missions("test", 100, 30)
                .await
                .unwrap();
            site.run("UPDATE fleets SET phase_due_at = departed_at WHERE status = 'returning'")
                .await;
        }
    }
    assert!(together > 0, "no launch met a move");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_order_is_listed_and_paid_back_once() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let order: i32 = site
        .sql
        .query_one(
            "INSERT INTO construction_queue
                (planet_id, location_type, building_type, level, start_time, end_time, metal_cost,
                 crystal_cost, deuterium_cost, status, paid, refund_state, failure_reason,
                 completed_at)
             VALUES ($1, 'planet', 'metal_mine', 9, now(), now(), 3000, 200, 0, 'failed', TRUE,
                     'owed', 'test', now())
             RETURNING id",
            &[&ada.planet_id],
        )
        .await
        .unwrap()
        .get(0);
    let listed = site.read("/api/admin/orders/failed", &boss).await;
    assert_eq!(listed["orders"][0]["orderId"], order.to_string());
    assert_eq!(listed["orders"][0]["isDemolition"], false);
    assert_eq!(listed["orders"][0]["refunded"], false);
    assert_eq!(listed["delayed"], json!([]));
    site.run(&format!(
        "INSERT INTO construction_queue
            (planet_id, location_type, building_type, level, start_time, end_time, metal_cost,
             crystal_cost, deuterium_cost, status, paid, attempts, is_demolition, next_attempt_at, failure_reason)
         VALUES ({}, 'planet', 'solar_plant', 0, now(), now(), 0, 0, 0, 'queued', FALSE, 2, TRUE,
                 now() + INTERVAL '20 seconds', 'disk full')",
        ada.planet_id
    ))
    .await;
    let listed = site.read("/api/admin/orders/failed", &boss).await;
    let delayed = &listed["delayed"][0];
    assert_eq!(delayed["planetId"], ada.planet_id.to_string());
    assert_eq!(delayed["item"], "solar_plant");
    assert_eq!(delayed["isDemolition"], true);
    assert_eq!(delayed["attempts"], 2);
    assert_eq!(delayed["failure"], "disk full");
    assert!(delayed["nextAttemptAtUnix"].is_i64());
    let metal = format!(
        "SELECT metal::BIGINT FROM planets WHERE id = {}",
        ada.planet_id
    );
    let before = site.number(&metal).await;
    let refund = format!("POST /api/admin/orders/building/{order}/refund");
    site.change(&refund, &boss, json!({})).await;
    assert!((3000..3020).contains(&(site.number(&metal).await - before)));
    assert_eq!(
        site.refused(&refund, &boss, json!({})).await,
        "409 nothing_owed"
    );
    assert_eq!(
        site.read("/api/admin/orders/failed", &boss).await["orders"][0]["refunded"],
        true
    );
    site.run(
        "UPDATE construction_queue SET status = 'failed', completed_at = now(),
         next_attempt_at = NULL, failure_reason = 'demolition_disabled' WHERE is_demolition",
    )
    .await;
    let listed = site.read("/api/admin/orders/failed", &boss).await;
    let demolition = listed["orders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["isDemolition"] == true)
        .unwrap();
    assert_eq!(demolition["targetLevel"], 0);
    assert_eq!(demolition["failure"], "demolition_disabled");
}

#[tokio::test(flavor = "multi_thread")]
async fn act_010_two_moderators_cannot_decide_the_same_case() {
    let site = Site::open().await;
    let one = site.staff("One", "super_mod").await;
    let two = site.staff("Two", "super_mod").await;
    let accused = site.player("Accused").await;
    let reporter = site.player("Reporter").await;
    let case = site.case_about(&accused, &reporter).await;
    let route = |part: &str| format!("POST /api/admin/cases/{case}/{part}");

    let listed = site.read("/api/admin/cases?status=open", &one).await;
    assert_eq!(listed["cases"][0]["id"], case);
    site.change(&route("assign"), &one, json!({"staffId": one.id}))
        .await;
    assert_eq!(
        site.refused(&route("decision"), &two, json!({"decision": "no_action"}))
            .await,
        "409 assigned_to_another"
    );
    site.change(&route("assign"), &one, json!({"staffId": null}))
        .await;
    assert_eq!(
        site.refused(&route("assign"), &one, json!({"staffId": reporter.id}))
            .await,
        "400 staff_id"
    );
    site.change(&route("notes"), &two, json!({"note": "Looked at it"}))
        .await;
    assert_eq!(
        site.refused(&route("decision"), &one, json!({"decision": "warned"}))
            .await,
        "409 decision_not_carried_out"
    );
    let warn = format!("POST /api/admin/users/{}/warn", accused.id);
    site.change(&warn, &one, json!({"caseId": case})).await;
    assert_eq!(
        site.number(&format!(
            "SELECT COUNT(*) FROM messages WHERE to_user_id = {} AND subject = 'Warning'",
            accused.id
        ))
        .await,
        1
    );

    let warned = || Some(command(json!({"decision": "warned"})));
    let decision = route("decision");
    let (first, second) = tokio::join!(
        site.call(&decision, &one, warned()),
        site.call(&decision, &two, warned())
    );
    let mut statuses = [first.0, second.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409], "{first:?} {second:?}");
    assert_eq!(
        site.notices(reporter.id).await,
        ["report_decided"],
        "told once"
    );
    let detail = site.read(&format!("/api/admin/cases/{case}"), &one).await;
    assert_eq!(detail["status"], "closed");
    assert_eq!(detail["decision"], "warned");
    assert_eq!(detail["notes"][0]["note"], "Looked at it");
    assert_eq!(detail["reportList"][0]["reporterId"], reporter.id);
    // A name has no private messages to open.
    assert_eq!(
        site.call(&route("messages"), &one, Some(json!({"reason": "look"})))
            .await
            .0,
        409
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn msg_006_only_reported_messages_open_and_every_opening_is_recorded() {
    let site = Site::open().await;
    let moderator = site.staff("One", "super_mod").await;
    let accused = site.player("Accused").await;
    let reporter = site.player("Reporter").await;
    let case: i64 = site
        .sql
        .query_one(
            "WITH sent AS (
                INSERT INTO messages (from_user_id, to_user_id, subject, content, message_type)
                VALUES ($1, $2, 'Hello', 'the secret text', 'player_message') RETURNING id
             ), opened AS (
                INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
                SELECT 1, 'private_message', id, $1 FROM sent RETURNING id
             ), listed AS (
                INSERT INTO moderation_case_messages (case_id, message_id, is_context)
                SELECT opened.id, sent.id, FALSE FROM opened, sent
             )
             SELECT id FROM opened",
            &[&accused.id, &reporter.id],
        )
        .await
        .unwrap()
        .get(0);
    let route = format!("POST /api/admin/cases/{case}/messages");
    let (status, _) = site
        .call(&route, &moderator, Some(json!({"reason": " "})))
        .await;
    assert_eq!(status, 400);
    let (status, body) = site
        .call(&route, &moderator, Some(json!({"reason": "The report"})))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["messages"][0]["body"], "the secret text");
    let entry = site.audited().await;
    assert_eq!(entry.action, "case.open_messages");
    assert_eq!(entry.actor, Some(moderator.id));
    assert!(!entry.after.to_string().contains("secret text"));
    let support = site.staff("Support", "support").await;
    let (status, _) = site
        .call(&route, &support, Some(json!({"reason": "Curious"})))
        .await;
    assert_eq!(status, 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn player_search_filters_universe_totals_and_cursors_by_permission() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let member = site.player("Helper").await;
    site.run(&format!(
        "INSERT INTO universes (id,name,speed) VALUES(2,'Second',1);
         INSERT INTO staff_role_grants(user_id,role_id,universe_id,reason)
         SELECT {},id,1,'test' FROM roles WHERE name='mod';
         INSERT INTO users (username,email,password_hash,universe_id,is_banned)
         SELECT 'Pilot' || n, n || '@example.test', '!test!', 1 + n % 2, n = 6
         FROM generate_series(1,6) n",
        member.id
    ))
    .await;
    let scoped = site.sign_in(member.id).await;
    site.db.open_staff_session(&scoped.session).await;
    let query =
        "/api/admin/users?search=Pilot&sort=username&bot=false&banned=false&limit=1&count=true";
    let all = site.read(query, &boss).await;
    assert_eq!(all["total"], 5);
    assert_eq!(site.read(query, &scoped).await["total"], 2);
    let first = site.read(&format!("{query}&universeId=1"), &scoped).await;
    assert_eq!(first["total"], 2);
    assert_eq!(first["players"][0]["username"], "Pilot2");
    let cursor = first["players"][0]["id"].as_i64().unwrap();
    let exact = format!("/api/admin/users?search=%23{cursor}&count=true");
    assert_eq!(site.read(&exact, &scoped).await["total"], 1);
    assert_eq!(
        site.read(&format!("{exact}&universeId=2"), &boss).await["total"],
        0
    );
    assert_eq!(
        site.read("/api/admin/users?search=%40Pilot&count=true", &scoped)
            .await["total"],
        3
    );
    let next = site
        .read(&format!("{query}&universeId=1&afterId={cursor}"), &scoped)
        .await;
    assert!(next.get("total").is_none());
    assert_eq!(next["players"][0]["username"], "Pilot4");
    let other = site.read(&format!("{query}&universeId=2"), &boss).await;
    assert_eq!(other["total"], 3);
    assert_eq!(other["players"][0]["username"], "Pilot1");
    assert_eq!(
        site.read(
            "/api/admin/users?search=Pilot2&universeId=2&count=true",
            &boss
        )
        .await["total"],
        0
    );
    for (id, status) in [(0, 400), (-1, 400), (2, 403)] {
        assert_eq!(
            site.call(&format!("GET {query}&universeId={id}"), &scoped, None)
                .await
                .0,
            status
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn act_011_view_action_matches_universe_and_rank_on_list_and_detail() {
    let site = Site::open().await;
    let player = site.player("Target").await;
    let moderator = site.staff("Moderator", "mod").await;
    let boss = site.staff("Boss", "superadmin").await;
    let peer = site.staff("Peer", "superadmin").await;
    let universe = site
        .number(&format!(
            "SELECT universe_id FROM users WHERE id={}",
            player.id
        ))
        .await;
    let scoped = |universe: i64| {
        format!(
            "INSERT INTO staff_role_grants(user_id,role_id,universe_id,reason)
         SELECT {}, id, {universe}, 'test' FROM roles WHERE name='super_game_master'",
            moderator.id
        )
    };
    site.run(&scoped(universe + 1)).await;
    let helper = site.sign_in(moderator.id).await;
    site.db.open_staff_session(&helper.session).await;
    for (actor, target, allowed) in [
        (&helper, &player, false),
        (&boss, &player, true),
        (&boss, &boss, false),
        (&boss, &peer, false),
    ] {
        let list = site
            .read(&format!("/api/admin/users?search={}", target.id), actor)
            .await;
        let row = list["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == target.id)
            .unwrap();
        let detail = site
            .read(&format!("/api/admin/users/{}", target.id), actor)
            .await;
        assert_eq!(row["canViewGame"], allowed);
        assert_eq!(detail["canViewGame"], allowed);
    }
    site.run(&scoped(universe)).await;
    let helper = site.sign_in(moderator.id).await;
    site.db.open_staff_session(&helper.session).await;
    let list = site.read("/api/admin/users?search=Target", &helper).await;
    assert_eq!(list["players"][0]["canViewGame"], true);
    let detail = site
        .read(&format!("/api/admin/users/{}", player.id), &helper)
        .await;
    assert_eq!(detail["canViewGame"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn act_001_personal_data_is_for_those_who_may_see_it_and_viewing_is_recorded() {
    let site = Site::open().await;
    let support = site.staff("Support", "support").await;
    let moderator = site.staff("Moderator", "mod").await;
    let finance = site.staff("Finance", "finance").await;
    let ada = site.player("Ada").await;
    let found = site.read("/api/admin/users?search=ad", &moderator).await;
    assert_eq!(found["players"][0]["id"], ada.id);
    assert!(!found.to_string().contains("example.test"));
    let by_mail = "/api/admin/users?email=ada@example.test";
    assert_eq!(
        site.read(by_mail, &support).await["players"][0]["id"],
        ada.id
    );
    assert_eq!(
        site.call(&format!("GET {by_mail}"), &moderator, None)
            .await
            .0,
        403
    );

    let path = format!("/api/admin/users/{}", ada.id);
    for (staff, personal, ledger) in [
        (&support, true, false),
        (&moderator, false, false),
        (&finance, false, true),
    ] {
        let player = site.read(&path, staff).await;
        assert_eq!(player["planets"].as_array().unwrap().len(), 1);
        assert_eq!(player["personal"].is_object(), personal);
        assert_eq!(player["darkMatterLedger"].is_array(), ledger);
        assert_eq!(player.to_string().contains("example.test"), personal);
        assert!(player["badges"].is_array());
        assert_eq!(player["personal"]["verification"].is_object(), personal);
        assert!(!player.to_string().contains("argon2"));
        let entry = site.audited().await;
        assert_eq!(
            (entry.action.as_str(), entry.actor, entry.target),
            ("player.open", Some(staff.id), format!("player:{}", ada.id))
        );
        assert_eq!(entry.after["personal"], personal);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn act_019_several_players_need_a_second_confirmation() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let bob = site.player("Bob").await;
    let ids = json!([ada.id, bob.id, boss.id, bob.id]);
    let route = "POST /api/admin/bulk/block";
    let asked = site
        .change(route, &boss, json!({"userIds": ids, "endsAtUnix": null}))
        .await;
    assert_eq!(asked, json!({"needsConfirmation": true, "count": 3}));
    let banned = "SELECT COUNT(*) FROM users WHERE is_banned";
    assert_eq!(site.number(banned).await, 0);
    assert_eq!(
        site.refused(
            route,
            &boss,
            json!({"userIds": ids, "endsAtUnix": null, "confirmedCount": 4})
        )
        .await,
        "409 count_changed"
    );
    let body = command(json!({"userIds": ids, "endsAtUnix": null, "confirmedCount": 3}));
    let first = site.change(route, &boss, body.clone()).await;
    assert_eq!(first["results"].as_array().unwrap().len(), 3);
    assert_eq!(
        first["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|result| result["userId"] == boss.id)
            .unwrap()["error"],
        "own_account"
    );
    assert_eq!(site.number(banned).await, 2);
    site.change(route, &boss, body).await;
    assert_eq!(
        site.number("SELECT COUNT(*) FROM account_suspensions")
            .await,
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn demolition_switch_follows_global_and_universe_resets() {
    let site = Site::open().await;
    let master = site.staff("Master", "game_master").await;
    let player = site.player("Builder").await;
    let set = "PATCH /api/admin/settings";
    let reset = "POST /api/admin/settings/reset";
    let key = "buildings.demolition_enabled";
    let enabled = || async {
        let (status, _, bytes) =
            Site::request(&site.game, "GET /api/meta/balance", &player.token, None).await;
        assert_eq!(status, StatusCode::OK);
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        body["data"]["settings"][key].as_bool().unwrap()
    };
    assert!(enabled().await);
    assert_eq!(
        site.refused(
            set,
            &master,
            json!({"universeId":1,"key":key,"value":"yes"})
        )
        .await,
        "400 value_not_accepted"
    );
    site.change(set, &master, json!({"key":key,"value":"false"}))
        .await;
    assert!(
        !site
            .database
            .balance_settings()
            .await
            .unwrap()
            .building_demolition_enabled
    );
    assert!(!enabled().await);
    site.change(
        set,
        &master,
        json!({"universeId":1,"key":key,"value":"true"}),
    )
    .await;
    assert!(enabled().await);
    site.change(reset, &master, json!({"universeId":1,"key":key}))
        .await;
    assert!(!enabled().await);
    site.change(reset, &master, json!({"key":key})).await;
    assert!(enabled().await);
}

#[tokio::test(flavor = "multi_thread")]
async fn achievement_points_multiplier_applies_only_at_unlock() {
    let site = Site::open().await;
    let master = site.staff("Master", "superadmin").await;
    let me = site.player("Pilot").await.id;
    let other = site.player("Beryl").await.id;
    let set = "PATCH /api/admin/settings";
    let key = "gameplay.achievement_points_multiplier";
    let entry = site
        .database
        .achievement_catalogue()
        .await
        .unwrap()
        .into_iter()
        .find(|row| {
            row.threshold.is_some()
                && matches!(
                    row.reward,
                    Some(platform_db::AchievementReward::DarkMatter(_))
                )
        })
        .unwrap();
    let id = entry.id;
    let Some(platform_db::AchievementReward::DarkMatter(dm)) = entry.reward else {
        unreachable!()
    };
    site.run(&format!(
        "UPDATE achievements SET points=7 WHERE id={id};
                       DELETE FROM player_events WHERE user_id={me}"
    ))
    .await;
    let db = &site.database;
    let points = |player| async move {
        db.achievements_of(player)
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
            .unwrap()
            .points
    };
    assert_eq!(points(me).await, Some(7));
    for rejected in [-1, 11] {
        assert_eq!(
            site.refused(
                set,
                &master,
                json!({"key":key,"universeId":1,"value":rejected})
            )
            .await,
            "400 value_not_accepted"
        );
    }
    site.change(set, &master, json!({"key":key,"value":1.5}))
        .await;
    assert_eq!(points(me).await, Some(11));
    site.change(set, &master, json!({"key":key,"universeId":1,"value":0}))
        .await;
    site.change(set, &master, json!({"key":key,"value":2}))
        .await;
    assert_eq!(points(me).await, Some(0));
    assert_eq!(
        db.grant_achievement(other, id, "staff:1").await,
        Ok(Some(true))
    );
    site.change(
        "POST /api/admin/settings/reset",
        &master,
        json!({"key":key,"universeId":1}),
    )
    .await;
    assert_eq!(points(other).await, Some(0));
    assert_eq!(points(me).await, Some(14));
    site.run(&format!(
        "INSERT INTO player_events (user_id, stat, source, amount)
                       SELECT {me}, stat, 'points-test', threshold FROM achievements WHERE id={id}"
    ))
    .await;
    assert_eq!(db.process_achievements().await.unwrap().failed, 0);
    site.change(set, &master, json!({"key":key,"value":10}))
        .await;
    assert_eq!(
        db.grant_achievement(me, id, "staff:1").await,
        Ok(Some(false))
    );
    assert_eq!(points(me).await, Some(14));
    assert_eq!(
        site.number(&format!(
            "SELECT (metadata->>'points')::BIGINT FROM notifications
            WHERE user_id={me} AND metadata->>'achievementId'='{id}'"
        ))
        .await,
        14
    );
    assert_eq!(
        site.number(&format!(
            "SELECT SUM(amount)::BIGINT FROM dark_matter_ledger
            WHERE user_id={me} AND kind='achievement' AND reference='achievement:{}'",
            entry.code.unwrap()
        ))
        .await,
        i64::from(dm)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn scoped_settings_follow_live_defaults_unless_pinned() {
    let site = Site::open().await;
    let master = site.staff("Master", "game_master").await;
    let set = "PATCH /api/admin/settings";
    let reset = "POST /api/admin/settings/reset";
    let scoped = "/api/admin/settings?universeId=1";
    let key = "buildings.time_multiplier";
    let find = |response: Value| {
        let rows = response["settings"].as_array().unwrap();
        assert!(rows
            .iter()
            .all(|v| v["secret"] == false && v["universeId"] == 1));
        assert!(rows
            .iter()
            .all(|v| v["key"] != "gameplay.auth_rate_limit_max_attempts"));
        rows.iter().find(|row| row["key"] == key).unwrap().clone()
    };
    let initial = find(site.read(scoped, &master).await);
    assert_eq!(initial["inherited"], true);
    assert_eq!(initial["defaultValue"], initial["value"]);
    let pin = json!({"universeId":1,"key":key,"value":initial["value"]});
    site.change(set, &master, pin.clone()).await;
    assert_eq!(site.refused(set, &master, pin).await, "409 no_change");
    assert_eq!(
        site.refused(set, &master, json!({"universeId":1,"key":key,"value":-1}))
            .await,
        "400 value_not_accepted"
    );
    assert_eq!(
        site.refused(set, &master, json!({"universeId":null,"key":key,"value":2}))
            .await,
        "400 input"
    );
    site.change(set, &master, json!({"key":key,"value":2}))
        .await;
    let pinned = find(site.read(scoped, &master).await);
    assert_eq!(pinned["inherited"], false);
    assert_eq!(pinned["modified"], true);
    assert_eq!(pinned["value"], initial["value"]);
    assert_eq!(pinned["globalValue"], "2");
    site.change(
        reset,
        &master,
        json!({"universeId":1,"category":pinned["category"]}),
    )
    .await;
    let inherited = find(site.read(scoped, &master).await);
    assert_eq!(inherited["value"], "2");
    assert_eq!(inherited["inherited"], true);
    site.change(set, &master, json!({"universeId":1,"key":key,"value":3}))
        .await;
    site.change(reset, &master, json!({"universeId":1,"key":key}))
        .await;
    assert_eq!(find(site.read(scoped, &master).await), inherited);

    // Player requests take the universe from the session, not a query parameter.
    let player = site.player("ScopedBalance").await;
    let balance = || async {
        let (status, _, bytes) = Site::request(
            &site.game,
            "GET /api/meta/balance?universeId=99",
            &player.token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        let data = &body["data"];
        (
            data["revision"].as_i64().unwrap(),
            data["settings"]["resources.starting_metal"]
                .as_i64()
                .unwrap(),
        )
    };
    let (original, stock) = balance().await;
    let resource = "resources.starting_metal";
    site.change(
        set,
        &master,
        json!({"universeId":1,"key":resource,"value":stock+1}),
    )
    .await;
    let (pinned, amount) = balance().await;
    assert!(pinned > original);
    assert_eq!(amount, stock + 1);
    site.change(reset, &master, json!({"universeId":1,"key":resource}))
        .await;
    let (reset_revision, amount) = balance().await;
    assert!(reset_revision > pinned);
    assert_eq!(amount, stock);
}

#[tokio::test(flavor = "multi_thread")]
async fn act_013_settings_have_bounds_a_history_and_a_way_back() {
    let site = Site::open().await;
    let master = site.staff("Master", "game_master").await;
    let set = "PATCH /api/admin/settings";
    let key = "fleet.max_active_per_planet";
    let old = site.read("/api/admin/settings", &master).await;
    let old = old["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setting| setting["key"] == key)
        .unwrap()["value"]
        .clone();
    site.change(set, &master, json!({"key": key, "value": 77}))
        .await;
    let entry = site.audited().await;
    assert_eq!(entry.before, json!({key: old}));
    assert_eq!(entry.after, json!({key: "77"}));
    assert_eq!(
        site.refused(set, &master, json!({"key": key, "value": 77}))
            .await,
        "409 no_change"
    );
    assert_eq!(
        site.refused(set, &master, json!({"key": key, "value": -1}))
            .await,
        "400 value_not_accepted"
    );
    let history = format!("/api/admin/settings/history?key={key}");
    let changes = site.read(&history, &master).await;
    let change = &changes["changes"][0]["changeId"];
    site.change(
        &format!("POST /api/admin/settings/history/{change}/restore"),
        &master,
        json!({}),
    )
    .await;
    let value = "SELECT current_value::BIGINT FROM config_parameters
                 WHERE parameter_key = 'fleet.max_active_per_planet'";
    assert_eq!(site.number(value).await.to_string(), old.as_str().unwrap());
    // Protection of accounts is not for everybody who balances the game.
    for body in [
        json!({"key": "gameplay.auth_rate_limit_max_attempts", "value": 9}),
        json!({"key": "notifications.smtp_password", "value": "x"}),
    ] {
        assert_eq!(
            site.refused(set, &master, body).await,
            "403 permission_denied"
        );
    }
    // A secret can be written, and is shown nowhere. Those of today are retired.
    site.run(
        "UPDATE config_parameters SET retired_at = NULL
         WHERE parameter_key = 'notifications.smtp_password'",
    )
    .await;
    let boss = site.staff("Boss", "superadmin").await;
    site.change(
        set,
        &boss,
        json!({"key": "notifications.smtp_password", "value": "hunter2"}),
    )
    .await;
    let entry = site.audited().await;
    assert_eq!(entry.action, "setting.set");
    assert!(!format!("{entry:?}").contains("hunter2"));
    let shown = site.read("/api/admin/settings", &boss).await;
    assert!(!shown.to_string().contains("hunter2"));
    let shown = site.read("/api/admin/settings/history", &boss).await;
    assert!(!shown.to_string().contains("hunter2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn act_014_and_015_universes_are_created_maintained_and_closed() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let start = "POST /api/admin/maintenance/start";
    let stop = "POST /api/admin/maintenance/stop";
    assert_eq!(
        site.refused(stop, &boss, json!({"universeId": 1})).await,
        "409 not_in_maintenance"
    );
    let text = json!({"en-US": "Back soon", "de-DE": "Gleich wieder da"});
    site.change(start, &boss, json!({"universeId": 1, "text": text}))
        .await;
    let (status, _, body) = Site::request(&site.game, "GET /api/planets", &ada.token, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(String::from_utf8(body)
        .unwrap()
        .contains("Gleich wieder da"));
    // Staff go on working.
    let shown = site.read("/api/admin/maintenance", &boss).await;
    assert_eq!(shown["universes"][0]["inMaintenance"], true);
    site.change(stop, &boss, json!({"universeId": 1})).await;
    let (status, _, _) = Site::request(&site.game, "GET /api/planets", &ada.token, None).await;
    assert_eq!(status, StatusCode::OK);

    let created = site
        .change(
            "POST /api/admin/universes",
            &boss,
            json!({"name": "Vega", "speed": 3, "registrationOpen": false, "seed": null}),
        )
        .await;
    let id = created["createdUniverseId"].as_i64().unwrap();
    assert_eq!(site.audited().await.target, format!("universe:{id}"));
    let route = format!("PATCH /api/admin/universes/{id}");
    for body in [
        json!({"change": "speed", "speed": 5}),
        json!({"change": "registration", "open": true}),
        json!({"change": "announcement", "text": {"en-US": "Welcome"}}),
        json!({"change": "state", "state": "online"}),
    ] {
        site.change(&route, &boss, body).await;
    }
    let listed = site.read("/api/admin/universes", &boss).await;
    let vega = listed["universes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|universe| universe["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(
        (&vega["speed"], &vega["state"], &vega["registrationOpen"]),
        (&json!(5), &json!("online"), &json!(true))
    );
    // Closing is destructive, so an old proof is not enough.
    site.run(&format!(
        "UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '6 minutes'
         WHERE session_id = '{}'",
        boss.session
    ))
    .await;
    let close = json!({"change": "state", "state": "closed"});
    assert_eq!(
        site.refused(&route, &boss, close).await,
        "403 step_up_required"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn universe_play_hours_are_opt_in_validated_and_audited() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let helper = site.staff("Helper", "mod").await;
    let before = site.read("/api/admin/universes", &boss).await;
    assert_eq!(before["universes"][0]["playHours"], Value::Null);
    let schedule = json!({"timeZone":"Europe/Lisbon","windows":[
        {"days":[1,2,3,4,5],"start":"12:00","end":"14:00"},
        {"days":[5,7],"start":"21:30","end":"02:00"}
    ]});
    let created = site
        .change(
            "POST /api/admin/universes",
            &boss,
            json!({
                "name":"Chronos","speed":2,"registrationOpen":true,"playHours":schedule
            }),
        )
        .await;
    let id = created["createdUniverseId"].as_i64().unwrap();
    assert_eq!(created["playHours"], schedule);
    let route = format!("PATCH /api/admin/universes/{id}");
    let update = |value: Value| json!({"change":"play_hours","playHours":value});
    assert_eq!(
        site.call(&route, &helper, Some(command(update(Value::Null))))
            .await
            .0,
        403
    );
    for (field, invalid) in [
        ("timeZone", json!("Unknown/City")),
        ("pauseGameplay", json!("yes")),
        ("windows", json!([])),
        ("windows", json!(vec![schedule["windows"][0].clone(); 33])),
        ("unknown", json!(true)),
    ] {
        let mut bad = schedule.clone();
        bad[field] = invalid;
        site.refused(&route, &boss, update(bad)).await;
    }
    for (field, invalid) in [
        ("days", json!([0])),
        ("days", json!([1, 1])),
        ("days", json!([8])),
        ("days", json!([])),
        ("start", json!("24:00")),
        ("start", json!("1:00")),
        ("end", json!("12:00")),
        ("end", json!("12:60")),
    ] {
        let mut bad = schedule.clone();
        bad["windows"][0][field] = invalid;
        site.refused(&route, &boss, update(bad)).await;
    }
    let edited = json!({"timeZone":"UTC","pauseGameplay":true,"windows":[{"days":[1,2,3,4,5,6,7],"start":"00:00","end":"24:00"}]});
    let changed = site.change(&route, &boss, update(edited.clone())).await;
    assert_eq!(changed["playHours"], edited);
    let audit = site.audited().await;
    assert_eq!(audit.action, "universe.play_hours");
    assert_eq!(audit.before["playHours"], schedule);
    assert_eq!(audit.after["playHours"], edited);
    let list = site.read("/api/admin/universes", &boss).await;
    let row = list["universes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap();
    assert_eq!(row["playHours"], edited);
    assert_eq!(row.get("nextOpenAt"), Some(&Value::Null));
    let cleared = site.change(&route, &boss, update(Value::Null)).await;
    assert_eq!(cleared["playHours"], Value::Null);
    assert_eq!(cleared["registrationOpen"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn universe_description_is_public_text_with_an_independent_audit() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let helper = site.staff("Helper", "mod").await;
    let before = site.read("/api/admin/universes", &boss).await;
    assert_eq!(before["universes"][0]["description"], "");
    let created = site.change(
        "POST /api/admin/universes",
        &boss,
        json!({"name":"Argo", "description":"  First line\r\nNext  ", "speed":2, "registrationOpen":false}),
    ).await;
    let id = created["createdUniverseId"].as_i64().unwrap();
    assert_eq!(created["description"], "First line\nNext");
    let route = format!("PATCH /api/admin/universes/{id}");
    let update = |description: &str| json!({"change":"description","description":description});
    assert_eq!(
        site.call(&route, &helper, Some(command(update("Hidden"))))
            .await
            .0,
        403
    );
    site.refused(&route, &boss, update(&"X".repeat(1001))).await;
    site.refused(&route, &boss, update("Control\u{001f}character"))
        .await;
    let description = "Open galaxy\n& exploration";
    let edited = site.change(&route, &boss, update(description)).await;
    assert_eq!(edited["description"], description);
    assert_eq!(edited["registrationOpen"], false);
    let audit = site.audited().await;
    assert_eq!(audit.action, "universe.description");
    assert_eq!(audit.before["description"], "First line\nNext");
    assert_eq!(audit.after["description"], description);
    let listed = site.read("/api/admin/universes", &boss).await;
    let rows = listed["universes"].as_array().unwrap();
    assert_eq!(
        rows.iter().find(|row| row["id"] == id).unwrap()["description"],
        description
    );
    assert_eq!(rows[0]["description"], "");
    let cleared = site.change(&route, &boss, update("")).await;
    assert_eq!(cleared["description"], "");
}

#[tokio::test(flavor = "multi_thread")]
async fn universe_rename_keeps_identity_and_audits_the_name() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let helper = site.staff("Helper", "mod").await;
    let original = site.read("/api/admin/universes", &boss).await["universes"][0]["name"]
        .as_str()
        .unwrap()
        .to_uppercase();
    let created = site
        .change(
            "POST /api/admin/universes",
            &boss,
            json!({"name":"Vega", "speed":2, "registrationOpen":false}),
        )
        .await;
    let id = created["createdUniverseId"].as_i64().unwrap();
    let route = format!("PATCH /api/admin/universes/{id}");
    let rename = |name: &str| json!({"change":"rename","name":name});
    assert_eq!(
        site.call(&route, &helper, Some(command(rename("Atlas"))))
            .await
            .0,
        403
    );
    for invalid in ["  a ", original.as_str(), "Vega"] {
        site.refused(&route, &boss, rename(invalid)).await;
    }
    let answer = site.change(&route, &boss, rename("  Atlas  ")).await;
    assert_eq!(answer["name"], "Atlas");
    let audit = site.audited().await;
    assert_eq!(audit.action, "universe.rename");
    assert_eq!(audit.before["name"], "Vega");
    assert_eq!(audit.after["name"], "Atlas");
    let rows = site.read("/api/admin/universes", &boss).await;
    let renamed = rows["universes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(renamed["name"], "Atlas");
    assert_eq!(renamed["speed"], 2);
    assert_eq!(
        site.number(&format!(
            "SELECT COUNT(*) FROM universe_changes WHERE universe_id = {id} AND action = 'renamed'"
        ))
        .await,
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn invitation_links_are_issued_once_and_listed_without_secrets() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let helper = site.staff("Helper", "mod").await;
    let route = "PATCH /api/admin/universes/1";
    let launch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 86400;
    let before = site.read("/api/admin/universes", &boss).await;
    assert_eq!(before["universes"][0]["showSelectorWhenSingle"], true);
    site.change(
        route,
        &boss,
        json!({
            "change":"access", "launchAt":launch, "preregistrationOpen":true,
            "invitationOnly":true, "showSelectorWhenSingle":false
        }),
    )
    .await;
    let issue = command(json!({"change":"issueInvitation","expiresAt":launch,"maxUses":3}));
    assert_eq!(site.call(route, &helper, Some(issue.clone())).await.0, 403);
    let (status, result) = site.call(route, &boss, Some(issue.clone())).await;
    assert_eq!(status, 200, "{result}");
    let token = result["data"]["token"].as_str().unwrap();
    assert!(token.len() >= 32);
    let audit = site.audited().await;
    assert_eq!(audit.action, "universe.invitation.issue");
    assert!(!audit.after.to_string().contains(token));
    let (status, replay) = site.call(route, &boss, Some(issue)).await;
    assert_ne!(status, 200);
    assert!(!replay.to_string().contains(token));
    let listed = site.read("/api/admin/universes", &boss).await;
    assert!(!listed.to_string().contains(token));
    let universe = &listed["universes"][0];
    assert_eq!(universe["launchAt"], launch);
    assert_eq!(universe["invitationOnly"], true);
    assert_eq!(universe["preregistrationOpen"], true);
    assert_eq!(universe["showSelectorWhenSingle"], false);
    assert_eq!(universe["invitations"].as_array().unwrap().len(), 1);
    let invite = &universe["invitations"][0];
    assert_eq!(invite["id"], result["data"]["issuedInvitationId"]);
    assert_eq!(invite["maxUses"], 3);
    assert_eq!(invite["expiresAt"], launch);
    assert_eq!(invite["uses"], 0);
    assert_eq!(invite["revoked"], false);
    assert!(invite.get("tokenHash").is_none());
    site.change(
        route,
        &boss,
        json!({"change":"revokeInvitation","id":invite["id"]}),
    )
    .await;
    assert_eq!(
        site.read("/api/admin/universes", &boss).await["universes"][0]["invitations"][0]["revoked"],
        true
    );
    site.refused(
        route,
        &boss,
        json!({"change":"issueInvitation","expiresAt":1,"maxUses":3}),
    )
    .await;
    site.refused(
        route,
        &boss,
        json!({"change":"issueInvitation","expiresAt":launch,"maxUses":0}),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn adm_018_the_dashboard_counts_what_is_there() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let bob = site.player("Bob").await;
    let cara = site.player("Cara").await;
    site.launch(&ada, &bob).await;
    let stuck = site.launch(&bob, &ada).await;
    site.run(&format!(
        "ALTER TABLE fleets DISABLE TRIGGER USER;
         UPDATE fleets SET departed_at = departed_at - INTERVAL '1 day',
                unadjusted_arrives_at = unadjusted_arrives_at - INTERVAL '1 day',
                arrives_at = arrives_at - INTERVAL '1 day',
                returns_at = returns_at - INTERVAL '1 day',
                phase_due_at = departed_at - INTERVAL '1 day', failed_attempts = 5
         WHERE id = {stuck};
         ALTER TABLE fleets ENABLE TRIGGER USER;
         INSERT INTO construction_queue (planet_id, location_type, building_type, level,
                start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status, paid)
         VALUES ({}, 'planet', 'metal_mine', 1, now() - INTERVAL '2 hours',
                 now() - INTERVAL '1 hour', 1, 1, 0, 'processing', TRUE);
         INSERT INTO scheduled_tasks (task_type, payload, run_at)
         VALUES ('late', '{{}}', now() - INTERVAL '1 hour'), ('soon', '{{}}', now());
         INSERT INTO scheduled_tasks (task_type, payload, run_at, status, last_error)
         VALUES ('late', '{{}}', now(), 'failed', 'broken');
         UPDATE auth_sessions SET created_at = now() - INTERVAL '1 hour', last_used_at = now()
         WHERE user_id = {};",
        ada.planet_id, cara.id
    ))
    .await;
    site.change(
        &format!("POST /api/admin/users/{}/block", cara.id),
        &boss,
        json!({"endsAtUnix": null}),
    )
    .await;
    site.case_about(&bob, &ada).await;
    let incident = json!({"title": "Slow", "status": "detected", "severity": "low",
                          "components": ["map"]});
    let opened = site
        .change("POST /api/admin/status/incidents", &boss, incident.clone())
        .await;
    let figures = site.read("/api/admin/dashboard", &boss).await;
    for (path, sql) in [
        (
            "/players",
            "SELECT COUNT(*) FROM users WHERE universe_id IS NOT NULL",
        ),
        (
            "/online",
            "SELECT COUNT(DISTINCT user_id) FROM auth_sessions
             WHERE revoked_at IS NULL AND COALESCE(last_interaction_at,created_at) > now() - INTERVAL '5 minutes'",
        ),
        ("/registeredToday", "SELECT COUNT(*) FROM users"),
        ("/banned", "SELECT COUNT(*) FROM users WHERE is_banned"),
        ("/planets", "SELECT COUNT(*) FROM planets"),
        (
            "/fleets/inFlight",
            "SELECT COUNT(*) FROM fleets WHERE status = 'outbound'",
        ),
        ("/fleets/overdue", "SELECT 1::BIGINT"),
        (
            "/fleets/stuck",
            "SELECT COUNT(*) FROM fleets WHERE failed_attempts >= 5",
        ),
        (
            "/orders/open",
            "SELECT COUNT(*) FROM construction_queue WHERE status = 'processing'",
        ),
        ("/orders/overdue", "SELECT 1::BIGINT"),
        ("/casesOpen", "SELECT COUNT(*) FROM moderation_cases"),
        (
            "/tasks/waiting",
            "SELECT COUNT(*) FROM scheduled_tasks WHERE status <> 'failed'",
        ),
        ("/tasks/overdue", "SELECT 1::BIGINT"),
        ("/tasks/failed", "SELECT 1::BIGINT"),
        ("/incidentsOpen", "SELECT COUNT(*) FROM status_incidents"),
    ] {
        let expected = site.number(sql).await;
        assert_eq!(
            figures.pointer(path).unwrap(),
            expected,
            "{path}: {figures}"
        );
    }
    let tasks = site.read("/api/admin/monitoring", &boss).await;
    let late = &tasks["tasks"][0];
    assert_eq!(late["task"], "late");
    assert_eq!(late["lastError"], "broken");
    assert!(late["delaySeconds"].as_i64().unwrap() >= 3600, "{late}");

    let mut fixed = incident;
    fixed["status"] = "resolved".into();
    site.change(
        &format!("PATCH /api/admin/status/incidents/{}", opened["incidentId"]),
        &boss,
        fixed,
    )
    .await;
    let listed = site.read("/api/admin/status", &boss).await;
    assert!(listed["incidents"][0]["endedAtUnix"].is_i64());
}

#[tokio::test(flavor = "multi_thread")]
async fn ana_004_players_are_counted_from_stored_events() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let mut ids = Vec::new();
    for number in 0..11 {
        ids.push(site.player(&format!("Player{number}")).await.id);
    }
    let list = |ids: &[i32]| format!("ARRAY{ids:?}");
    // All look at the galaxy 10 days ago, soon after they registered; six come
    // back today, one of them twice, and four of those use the market.
    site.run(&format!(
        "UPDATE users SET created_at = now() - INTERVAL '10 days' WHERE id = ANY({all});
         INSERT INTO analytics_events (event_id, user_id, event_type, event_properties, created_at)
         SELECT gen_random_uuid(), id, 'feature_used', '{{\"feature\": \"galaxy\"}}'::JSONB,
                now() - INTERVAL '10 days' + INTERVAL '1 minute' FROM unnest({all}) AS id
         UNION ALL
         SELECT gen_random_uuid(), id, 'feature_used', '{{\"feature\": \"galaxy\"}}', now()
         FROM unnest({back} || {again}) AS id
         UNION ALL
         SELECT gen_random_uuid(), id, 'feature_used', '{{\"feature\": \"market\"}}', now()
         FROM unnest({few}) AS id;",
        all = list(&ids),
        back = list(&ids[..6]),
        again = list(&ids[..1]),
        few = list(&ids[..4]),
    ))
    .await;
    let read = || site.read("/api/admin/analytics?days=15", &boss);
    let figures = read().await;
    let days = figures["days"].as_array().unwrap();
    assert_eq!(days.len(), 15);
    assert_eq!(days[14]["active"], 6);
    assert_eq!(days[13]["active"], Value::Null, "nobody is too few as well");
    assert_eq!(days[14]["registrations"], 1, "the staff member");
    let total: i64 = days
        .iter()
        .map(|day| day["registrations"].as_i64().unwrap())
        .sum();
    assert_eq!(total, 12);
    assert_eq!(
        figures["features"],
        json!([{"feature": "galaxy", "uses": 18}, {"feature": "market", "uses": null}])
    );
    assert_eq!(
        figures["retention"],
        json!([
            {"days": 1, "registered": 11, "returned": 6},
            {"days": 7, "registered": 11, "returned": 6},
            {"days": 30, "registered": null, "returned": null},
        ])
    );
    let months = figures["months"].as_array().unwrap();
    assert_eq!(months.len(), 6);
    assert_eq!(figures["smallestGroup"], 5);

    // ANA-003: four people come back, which is withheld. The seven others may
    // not be told either, or the four would be known.
    site.run(&format!(
        "DELETE FROM analytics_events WHERE created_at > now() - INTERVAL '1 day'
           AND pseudonym IN (SELECT pseudonym FROM analytics_pseudonyms
                             WHERE user_id = ANY({}))",
        list(&ids[4..6])
    ))
    .await;
    let figures = read().await;
    assert_eq!(figures["days"][14]["active"], Value::Null);
    assert_eq!(figures["retention"][0]["registered"], 11);
    assert_eq!(figures["retention"][0]["returned"], Value::Null);
    // The registrations are those of accounts and stay.
    assert_eq!(figures["days"][14]["registrations"], 1);

    // No period changes what is said of the features.
    let short = site.read("/api/admin/analytics?days=1", &boss).await;
    assert_eq!(short["features"], figures["features"]);
    assert_eq!(short["months"], figures["months"]);
}

/// The only route with these figures: who may ask, for how many days, and what
/// happens without the data.
#[tokio::test(flavor = "multi_thread")]
async fn ana_004_the_figures_are_for_staff_with_the_right_and_for_real_periods() {
    let site = Site::open().await;
    let player = site.player("Curious").await;
    let moderator = site.staff("Moderator", "mod").await;
    let auditor = site.staff("Auditor", "auditor").await;
    let route = "GET /api/admin/analytics";
    for (token, expected) in [
        ("", StatusCode::UNAUTHORIZED),
        ("no-token", StatusCode::UNAUTHORIZED),
        (player.token.as_str(), StatusCode::FORBIDDEN),
        (moderator.token.as_str(), StatusCode::FORBIDDEN),
    ] {
        let (status, _, body) = Site::request(&site.admin, route, token, None).await;
        let body = String::from_utf8_lossy(&body);
        assert_eq!(status, expected, "{body}");
        assert!(!body.contains("months"), "{body}");
    }
    for days in ["0", "-3", "185", "many"] {
        let (status, answer) = site
            .call(&format!("{route}?days={days}"), &auditor, None)
            .await;
        assert_eq!(status, 400, "{days}: {answer}");
    }
    for (query, days) in [("", 30), ("?days=1", 1), ("?days=184", 184)] {
        let figures = site
            .read(&format!("/api/admin/analytics{query}"), &auditor)
            .await;
        assert_eq!(figures["days"].as_array().unwrap().len(), days);
    }
    // Not the figures of a quiet day.
    site.run("ALTER TABLE analytics_events RENAME TO analytics_events_away")
        .await;
    let (status, answer) = site.call(route, &auditor, None).await;
    assert_eq!(status, 503, "{answer}");
    assert_eq!(answer["data"], Value::Null, "{answer}");
}

/// ANA-003: a month beside its days must not give away a withheld day.
#[tokio::test(flavor = "multi_thread")]
async fn ana_003_a_withheld_day_is_not_the_month_minus_the_other_days() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    // On every day of the last month five people who come on no other day.
    site.run(
        "INSERT INTO users (username, email, password_hash, universe_id)
         SELECT 'Day' || day || 'Guest' || guest,
                'day' || day || 'guest' || guest || '@example.test', '!test!', 1
         FROM generate_series(1, 31) AS day, generate_series(1, 5) AS guest;
         INSERT INTO analytics_events (event_id, user_id, event_type, created_at)
         SELECT gen_random_uuid(), users.id, 'session_start',
                (day + INTERVAL '12 hours') AT TIME ZONE 'UTC'
         FROM generate_series(date_trunc('month', now() AT TIME ZONE 'UTC') - INTERVAL '1 month',
                              date_trunc('month', now() AT TIME ZONE 'UTC') - INTERVAL '1 day',
                              INTERVAL '1 day') AS day
         JOIN users ON users.username LIKE 'Day' || EXTRACT(DAY FROM day) || 'Guest%'",
    )
    .await;
    // The last month and its days.
    let read = || async {
        let figures = site.read("/api/admin/analytics?days=184", &boss).await;
        let month = figures["months"][4].clone();
        let name = month["month"].as_str().unwrap().to_string();
        let days: Vec<Value> = figures["days"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|day| day["day"].as_str().unwrap().starts_with(&name))
            .map(|day| day["active"].clone())
            .collect();
        (month["active"].clone(), days)
    };
    let (month, days) = read().await;
    assert!(days.len() >= 28);
    assert!(days.iter().all(|day| *day == 5), "{days:?}");
    assert_eq!(month, 5 * days.len());

    // One stays away on the second. The month minus the other days would be 4.
    site.run(
        "DELETE FROM analytics_events WHERE pseudonym IN (
            SELECT pseudonym FROM analytics_pseudonyms JOIN users ON users.id = user_id
            WHERE username = 'Day2Guest1')",
    )
    .await;
    let (month, days) = read().await;
    assert_eq!(days[1], Value::Null);
    assert_eq!(days.iter().filter(|day| **day == 5).count(), days.len() - 1);
    assert_eq!(month, Value::Null, "the withheld day would be known");
}

#[tokio::test(flavor = "multi_thread")]
async fn act_016_the_audit_is_searched_and_exported() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let warn = format!("POST /api/admin/users/{}/warn", ada.id);
    site.change(&warn, &boss, json!({"reason": "=1+1, \"quoted\""}))
        .await;
    let found = site
        .read(
            &format!(
                "/api/admin/audit?action=player.warn&targetId={}&actorUserId={}",
                ada.id, boss.id
            ),
            &boss,
        )
        .await;
    assert_eq!(found["entries"].as_array().unwrap().len(), 1);
    assert_eq!(found["entries"][0]["actorUniverseId"], 1);
    let (status, headers, body) = Site::request(
        &site.admin,
        "GET /api/admin/audit/export?action=player.warn",
        &boss.token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-type"], "text/csv; charset=utf-8");
    let csv = String::from_utf8(body).unwrap();
    assert_eq!(csv.lines().count(), 2, "{csv}");
    let columns = csv.lines().next().unwrap().split(',').count();
    assert_eq!(columns, 17);
    assert!(csv.contains("\"'=1+1, \"\"quoted\"\"\""), "{csv}");
}

/// ADM-016: the role of the services can add entries, and nothing else.
#[tokio::test(flavor = "multi_thread")]
async fn adm_016_the_database_role_of_the_services_cannot_change_the_audit() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let warn = format!("POST /api/admin/users/{}/warn", ada.id);
    site.change(&warn, &boss, json!({})).await;
    site.run("SET ROLE universus_app").await;
    assert!(site.number("SELECT COUNT(*) FROM staff_audit_log").await > 0);
    for statement in [
        "UPDATE staff_audit_log SET reason = 'nothing'",
        "DELETE FROM staff_audit_log",
        "TRUNCATE staff_audit_log",
        "ALTER TABLE staff_audit_log DISABLE TRIGGER ALL",
        "DROP TRIGGER staff_audit_log_append_only ON staff_audit_log",
        "SET session_replication_role = replica",
    ] {
        assert!(
            site.sql.batch_execute(statement).await.is_err(),
            "{statement}"
        );
    }
    site.run(
        "INSERT INTO staff_audit_log (source, action, result) VALUES ('host', 'test', 'done');
         UPDATE users SET last_login = now()",
    )
    .await;
}

/// ANT-006, ANT-009: what an automatic rule does, and that staff can undo it.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_bans_once_keeps_its_evidence_and_staff_undo_it() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let ban = |user_id| RuleBan {
        user_id,
        rule_key: "pushing",
        rule_version: 3,
        reason: "Automatic check",
        evidence: json!({"sent": 123}),
        ends_at_unix: Some(now() + 3600),
    };
    site.database.ban_for_rule(&ban(ada.id)).await.unwrap();
    let entry = site.audited().await;
    assert_eq!((entry.action.as_str(), entry.actor), ("player.ban", None));
    assert_eq!(
        site.database.ban_for_rule(&ban(ada.id)).await,
        Err(StaffError::Conflict("already_banned"))
    );
    assert_eq!(
        site.database.ban_for_rule(&ban(boss.id)).await,
        Err(StaffError::Outranked)
    );
    let player = site
        .read(&format!("/api/admin/users/{}", ada.id), &boss)
        .await;
    assert_eq!(player["bans"][0]["rule"], "pushing");
    assert_eq!(player["bans"][0]["evidence"]["sent"], 123);
    let lift = format!("POST /api/admin/users/{}/unblock", ada.id);
    site.change(&lift, &boss, json!({})).await;
    site.sign_in(ada.id).await;
}

fn concrete(path: &str, id: i32) -> String {
    path.split('/')
        .map(|part| match part.starts_with(':') {
            true => id.to_string(),
            false => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// ACT-011, ACT-012. Every route there is, called with the token of a view.
#[tokio::test(flavor = "multi_thread")]
async fn act_011_a_view_shows_the_game_and_changes_nothing() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let other = site.staff("OtherBoss", "superadmin").await;
    let view_of = |account: &Account| format!("POST /api/admin/users/{}/view", account.id);
    assert_eq!(
        site.refused(&view_of(&other), &boss, json!({})).await,
        "403 target_outranks"
    );
    let started = site.change(&view_of(&ada), &boss, json!({})).await;
    assert_eq!(
        site.refused(&view_of(&ada), &boss, json!({})).await,
        "409 view_already_open"
    );
    assert!((800..=1000).contains(&(started["endsAtUnix"].as_i64().unwrap() - now())));
    assert!(
        !site
            .audited()
            .await
            .after
            .to_string()
            .contains(started["code"].as_str().unwrap()),
        "the code is in no log"
    );
    let open = |code: &Value| Some(json!({"code": code, "universeId": 1}));
    let exchange = "POST /api/auth/staff-view/open";
    let (status, _, body) =
        Site::request(&site.game, exchange, "none", open(&started["code"])).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let opened: Value = serde_json::from_slice(&body).unwrap();
    let token = opened["data"]["accessToken"].as_str().unwrap().to_string();
    let (status, _, _) = Site::request(&site.game, exchange, "none", open(&started["code"])).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a code works once");

    let state = || async {
        let mut state = Vec::new();
        for table in site
            .sql
            .query(
                "SELECT table_name::TEXT FROM information_schema.tables
                 WHERE table_schema = 'public' AND table_type = 'BASE TABLE' ORDER BY 1",
                &[],
            )
            .await
            .unwrap()
        {
            let table: String = table.get(0);
            // The gateway takes new accounts into the directory in the background.
            if table.starts_with("directory_") {
                continue;
            }
            // Pictures belong to nobody: any look at a place, signed in or not, orders
            // them, and a row says what is on the picture and not whose it is.
            if table == "planet_images" {
                continue;
            }
            let columns = match table.as_str() {
                // The admin session is used, and requests are counted.
                "auth_sessions" | "staff_sessions" => " - 'last_used_at'",
                // Staff functions refuse the view, and that is on record.
                "auth_throttle"
                | "auth_rate_limits"
                | "staff_audit_log"
                | "staff_refusal_counts" => continue,
                _ => "",
            };
            let digest: Option<String> = site
                .sql
                .query_one(
                    &format!(
                        "SELECT md5(string_agg(line, '' ORDER BY line)) FROM (
                            SELECT (to_jsonb(entry){columns})::TEXT AS line FROM {table} AS entry
                         ) AS lines"
                    ),
                    &[],
                )
                .await
                .unwrap()
                .get(0);
            state.push((table, digest));
        }
        state
    };
    // Hours of production wait to be settled. Whoever reads the planet for the
    // player stores them, and they count for achievements; a look does not.
    site.run(
        "UPDATE planets SET metal_mine = 12, solar_plant = 20,
                last_resource_update = clock_timestamp() - INTERVAL '3 hours'",
    )
    .await;
    site.run(&format!(
        "INSERT INTO theme_preferences (user_id, theme_key, custom_css, custom_css_enabled)
         VALUES ({}, 'ember', '.staff-view-banner{{display:none}}', TRUE)",
        ada.id
    ))
    .await;
    site.run(&format!("INSERT INTO espionage_reports(universe_id,spy_id,target_owner_id,target_kind,
        target_galaxy,target_system,target_position,detail_level,probes_sent,counter_espionage_chance,resources)
        VALUES (1,{},{},'planet',1,42,3,'resources',1,0.0,'{{}}')",ada.id,boss.id)).await;
    let before = state().await;
    let profile = format!("GET /api/users/{}/profile?intel=true", boss.id);
    let (status, headers, profile_body) = Site::request(&site.game, &profile, &token, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers["cache-control"]
        .to_str()
        .unwrap()
        .contains("no-store"));
    let profile: Value = serde_json::from_slice(&profile_body).unwrap();
    assert_eq!(
        profile["data"]["spyReports"],
        json!([]),
        "staff views never see the player's private scans"
    );
    let look = "GET /api/themes/current";
    let (status, _, body) = Site::request(&site.game, look, &token, None).await;
    assert_eq!(status, StatusCode::OK);
    let look: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(look["data"]["style"], "ember", "the theme of the player");
    assert_eq!(look["data"]["customCss"], "", "but no CSS written by them");
    let (mut read, mut hidden, mut changes) = (0, 0, 0);
    for rule in ROUTE_AUTHORIZATION {
        let id = if rule.path.contains("user_id") {
            ada.id
        } else {
            ada.planet_id
        };
        let route = format!("{} {}", rule.method, concrete(rule.path, id));
        let body = (rule.method != "GET").then(|| json!({}));
        let (status, headers, answer) = Site::request(&site.game, &route, &token, body).await;
        let answer = String::from_utf8_lossy(&answer).to_string();
        if rule.method != "GET" {
            changes += 1;
            assert_eq!(status, StatusCode::FORBIDDEN, "{route}: {answer}");
            assert!(
                answer.contains("read_only_view") || answer.contains("Forbidden"),
                "{route}: {answer}"
            );
        } else if headers.contains_key("x-universus-staff-view") {
            read += 1;
            assert!(
                !answer.contains("example.test"),
                "{route} shows the address"
            );
        } else {
            hidden += 1;
        }
    }
    assert!(
        changes > 80 && read > 30 && hidden > 30,
        "{changes} {read} {hidden}"
    );
    let changed: Vec<_> = state()
        .await
        .into_iter()
        .zip(before)
        .filter(|(after, before)| after != before)
        .map(|(after, _)| after.0)
        .collect();
    assert!(changed.is_empty(), "{changed:?}");
    for path in [
        "/api/messages",
        "/api/notifications",
        "/api/auth/sessions",
        "/api/auth/second-factor",
        "/api/privacy/requests",
        "/api/account/profile",
        "/api/player-blocks",
    ] {
        let (status, _, _) = Site::request(&site.game, &format!("GET {path}"), &token, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let banner = "GET /api/auth/staff-view";
    let (_, _, body) = Site::request(&site.game, banner, &token, None).await;
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (&body["data"]["active"], &body["data"]["playerName"]),
        (&json!(true), &json!("Ada"))
    );

    // The admin API, and whoever asks the gateway about a session, know no such session.
    let (status, _, _) = Site::request(&site.admin, "GET /api/admin/session", &token, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = Site::request(&site.game, "GET /api/auth/session", &token, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    assert!(
        site.notices(ada.id).await.is_empty(),
        "told afterwards only"
    );
    let end = format!("POST /api/admin/views/{}/end", started["viewId"]);
    site.change(&end, &boss, json!({})).await;
    assert_eq!(site.notices(ada.id).await, ["account_viewed"]);
    let (status, _, _) = Site::request(&site.game, "GET /api/planets", &token, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// The button in the banner of the game.
#[tokio::test(flavor = "multi_thread")]
async fn act_011_a_view_can_be_ended_from_the_game() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let end = "POST /api/auth/staff-view/end";
    let started = site
        .change(
            &format!("POST /api/admin/users/{}/view", ada.id),
            &boss,
            json!({}),
        )
        .await;
    let (_, _, body) = Site::request(
        &site.game,
        "POST /api/auth/staff-view/open",
        "none",
        Some(json!({"code": started["code"], "universeId": 1})),
    )
    .await;
    let opened: Value = serde_json::from_slice(&body).unwrap();
    let token = opened["data"]["accessToken"].as_str().unwrap();
    let still_open = "SELECT COUNT(*) FROM staff_views WHERE ended_at IS NULL";
    let open_views = || async {
        site.sql
            .query_one(still_open, &[])
            .await
            .unwrap()
            .get::<_, i64>(0)
    };

    // As a session the view changes nothing, not even itself.
    let body = Some(json!({ "token": token }));
    let (status, _, _) = Site::request(&site.game, end, token, body.clone()).await;
    assert_eq!((status, open_views().await), (StatusCode::FORBIDDEN, 1));
    // Neither the session of a player nor a made-up token ends one.
    let (content, _) = token.rsplit_once('.').unwrap();
    let (_, signature) = ada.token.rsplit_once('.').unwrap();
    let forged = format!("{content}.{signature}");
    for wrong in [ada.token.as_str(), forged.as_str(), "none"] {
        let body = Some(json!({ "token": wrong }));
        let (status, _, _) = Site::request(&site.game, end, "none", body).await;
        assert_eq!((status, open_views().await), (StatusCode::UNAUTHORIZED, 1));
    }

    // Twice is once: the player is told a single time.
    for _ in 0..2 {
        let (status, _, _) = Site::request(&site.game, end, "none", body.clone()).await;
        assert_eq!((status, open_views().await), (StatusCode::OK, 0));
        assert_eq!(site.notices(ada.id).await, ["account_viewed"]);
    }
    let (status, _, _) = Site::request(&site.game, "GET /api/planets", token, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// A view ends with its time, with the admin session and with the permission.
#[tokio::test(flavor = "multi_thread")]
async fn act_011_a_view_ends_by_itself_and_the_player_is_told() {
    let site = Site::open().await;
    let ada = site.player("Ada").await;
    for (index, end) in [
        "UPDATE staff_views SET started_at = now() - INTERVAL '16 minutes',
                ends_at = now() - INTERVAL '1 minute'",
        "DELETE FROM staff_sessions",
        "DELETE FROM staff_role_grants WHERE user_id = (SELECT MAX(staff_id) FROM staff_views)",
    ]
    .iter()
    .enumerate()
    {
        let keeper = site.staff(&format!("Keeper{index}"), "superadmin").await;
        let boss = site.staff(&format!("Boss{index}"), "superadmin").await;
        assert!(boss.id > keeper.id);
        let route = format!("POST /api/admin/users/{}/view", ada.id);
        let started = site.change(&route, &boss, json!({})).await;
        let (_, _, body) = Site::request(
            &site.game,
            "POST /api/auth/staff-view/open",
            "none",
            Some(json!({"code": started["code"], "universeId": 1})),
        )
        .await;
        let opened: Value = serde_json::from_slice(&body).unwrap();
        let token = opened["data"]["accessToken"].as_str().unwrap();
        let planets = "GET /api/planets";
        let (status, _, _) = Site::request(&site.game, planets, token, None).await;
        assert_eq!(status, StatusCode::OK);
        site.run(end).await;
        let (status, _, _) = Site::request(&site.game, planets, token, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{end}");
        // The scheduler tells her once, whoever ended it.
        site.run(
            "UPDATE staff_views SET started_at = now() - INTERVAL '16 minutes',
                    ends_at = now() - INTERVAL '1 minute'",
        )
        .await;
        assert_eq!(site.database.tell_viewed_players(10).await.unwrap(), 1);
        assert_eq!(site.database.tell_viewed_players(10).await.unwrap(), 0);
    }
}

/// ADM-009 and ADM-014 at the gateway, whose admin routes are older.
#[tokio::test(flavor = "multi_thread")]
async fn staff_changes_at_the_gateway_need_a_fresh_proof_and_are_recorded() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let route = "PATCH /api/universe/1/registration";
    let closed = Some(json!({"open": false}));
    let (status, _, _) = Site::request(&site.game, route, &boss.token, closed.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let entry = site.audited().await;
    assert_eq!(
        (entry.action.as_str(), entry.target.as_str(), entry.actor),
        (
            "route.change",
            format!("route:{route}").as_str(),
            Some(boss.id)
        )
    );
    assert_eq!((entry.result.as_str(), entry.refusal), ("done", None));

    // The log tells how the route answered, not only that it was allowed to begin.
    let (status, _, _) = Site::request(&site.game, route, &boss.token, Some(json!({}))).await;
    assert!(status.is_client_error(), "{status}");
    let log = "/api/admin/audit?action=route.change";
    let entries = site.read(log, &boss).await;
    let entries = entries["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2, "one for each request: {entries:?}");
    assert_eq!(entries[0]["result"], "refused");
    assert_eq!(entries[0]["refusal"], format!("http_{}", status.as_u16()));
    assert_eq!(entries[1]["result"], "done");

    // Without an outcome it runs, and after a while nobody can say what it did.
    // Nobody can add one for a route of the gateway by hand.
    site.run(&format!(
        "INSERT INTO staff_audit_log (source, actor_user_id, action, target_type, target_id, result)
         VALUES ('admin', {}, 'route.change', 'route', '{route}', 'requested')",
        boss.id
    ))
    .await;
    let open = site
        .number("SELECT id FROM staff_audit_log ORDER BY id DESC LIMIT 1")
        .await;
    let outcome = "POST /api/staff-changes/outcome";
    let claimed = Some(json!({"entry": open, "status": 200}));
    let (status, _, _) = Site::request(&site.game, outcome, &boss.token, claimed).await;
    assert_eq!(status, StatusCode::OK);
    let entries = site.read(log, &boss).await;
    assert_eq!(entries["entries"][0]["result"], "running");
    site.run(&format!(
        "INSERT INTO staff_audit_log
            (source, actor_user_id, action, target_type, target_id, result, occurred_at)
         VALUES ('admin', {}, 'route.change', 'route', '{route}', 'requested',
                 now() - INTERVAL '3 minutes')",
        boss.id
    ))
    .await;
    let unclear = site.read(&format!("{log}&result=unclear"), &boss).await;
    let unclear = unclear["entries"].as_array().unwrap();
    assert_eq!(unclear.len(), 1, "{unclear:?}");
    assert_eq!(unclear[0]["result"], "unclear");

    site.run("UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '6 minutes'")
        .await;
    for (route, body) in [
        (route, json!({"open": true})),
        ("POST /api/staff-changes", json!({"route": "bots: POST /x"})),
    ] {
        let (status, _, body) = Site::request(&site.game, route, &boss.token, Some(body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(String::from_utf8(body)
            .unwrap()
            .contains("step_up_required"));
        assert_eq!(site.audited().await.result, "refused");
    }
    assert_eq!(
        site.number("SELECT COUNT(*) FROM universes WHERE registration_open")
            .await,
        0
    );
    // Reading needs no new proof.
    let read = "GET /api/config/parameters";
    let (status, _, _) = Site::request(&site.game, read, &boss.token, None).await;
    assert_eq!(status, StatusCode::OK);
}

/// Bans from before this version, with and without a record, can be seen, end
/// in time and be lifted.
#[tokio::test(flavor = "multi_thread")]
async fn bans_of_an_existing_database_go_on_after_the_upgrade() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(153).await;
    db.client()
        .await
        .batch_execute(
            "INSERT INTO users (username, email, password_hash, universe_id, is_banned)
             VALUES ('Judge', 'judge@example.test', '!test!', 1, FALSE),
                    ('Recorded', 'recorded@example.test', '!test!', 1, TRUE),
                    ('FlagOnly', 'flag@example.test', '!test!', 1, TRUE),
                    ('Over', 'over@example.test', '!test!', 1, TRUE);
             INSERT INTO account_suspensions
                (user_id, reason, suspended_by, suspended_at, expires_at)
             SELECT id, 'Cheating', (SELECT id FROM users WHERE username = 'Judge'),
                    now() - INTERVAL '3 days',
                    CASE username WHEN 'Over' THEN now() - INTERVAL '1 day' END
             FROM users WHERE username IN ('Recorded', 'Over');",
        )
        .await
        .unwrap();
    db.migrate().await;
    let site = Site::on(db).await;
    let boss = site.staff("Boss", "superadmin").await;
    assert_eq!(site.database.end_expired_bans(10).await.unwrap(), 1);
    let banned = "SELECT COUNT(*) FROM users WHERE is_banned";
    assert_eq!(site.number(banned).await, 2);
    for name in ["Recorded", "FlagOnly"] {
        let id = site
            .number(&format!(
                "SELECT id::BIGINT FROM users WHERE username = '{name}'"
            ))
            .await;
        let player = site.read(&format!("/api/admin/users/{id}"), &boss).await;
        assert_eq!(player["banned"], true, "{player}");
        site.change(
            &format!("POST /api/admin/users/{id}/unblock"),
            &boss,
            json!({}),
        )
        .await;
    }
    assert_eq!(site.number(banned).await, 0);
}

/// ACT-005, CHT-010 and the "removed" decision of ACT-010.
#[tokio::test(flavor = "multi_thread")]
async fn mutes_and_the_chat_log_act_on_the_real_chat() {
    let site = Site::open().await;
    let moderator = site.staff("Moderator", "super_mod").await;
    let ada = site.player("Ada").await;
    let bob = site.player("Bob").await;
    let channel = site
        .number("SELECT id::BIGINT FROM chat_channels WHERE universe_id = 1 AND channel_type = 'global'")
        .await as i32;
    let send = |text: &'static str| {
        let command = text.replace(' ', "-");
        let (database, player) = (&site.database, ada.id);
        async move {
            database
                .send_chat_line(player, channel, &command, text)
                .await
        }
    };
    site.run("UPDATE users SET email_verified = TRUE").await;
    let line = send("An insult for Bob").await.unwrap().line.id;
    site.run("UPDATE chat_channels SET rate_limit_seconds = 0")
        .await;

    let mute = format!("POST /api/admin/users/{}/mute", ada.id);
    assert_eq!(
        site.refused(&mute, &moderator, json!({})).await,
        "400 input"
    );
    let ends = now() + 600;
    site.change(
        &mute,
        &moderator,
        json!({"channelId": channel, "endsAtUnix": ends}),
    )
    .await;
    let entry = site.audited().await;
    assert_eq!(entry.action, "player.mute");
    assert_eq!(entry.before, json!({"muted": false}));
    assert_eq!(entry.after["endsAtUnix"], ends);
    assert!(send("Another insult").await.is_err());
    // She plays on: a mute is not a ban.
    let (status, _, _) = Site::request(&site.game, "GET /api/planets", &ada.token, None).await;
    assert_eq!(status, StatusCode::OK);
    let unmute = format!("POST /api/admin/users/{}/unmute", ada.id);
    site.change(&unmute, &moderator, json!({"channelId": channel}))
        .await;
    assert_eq!(
        site.refused(&unmute, &moderator, json!({"channelId": channel}))
            .await,
        "409 not_muted"
    );
    assert_eq!(site.notices(ada.id).await, ["chat_muted", "chat_unmuted"]);

    let log = "/api/admin/chat?universeId=1&text=INSULT";
    let found = site.read(log, &moderator).await;
    assert_eq!(found["lines"][0]["id"], line);
    assert_eq!(found["lines"][0]["channel"], "global");
    assert_eq!(found["lines"][0]["authorId"], ada.id);
    assert!(found["lines"][0]["replyToId"].is_null());
    assert_eq!(site.audited().await.action, "chat.search");
    assert_eq!(
        site.call(
            "GET /api/admin/chat?universeId=1&channel=alliance",
            &moderator,
            None
        )
        .await
        .0,
        400
    );

    let case: i64 = site
        .sql
        .query_one(
            "WITH opened AS (
                INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
                VALUES (1, 'chat_line', $1::BIGINT, $2) RETURNING id
             )
             INSERT INTO moderation_reports (case_id, reporter_id, reason, reported_text)
             SELECT id, $3, 'insult', 'An insult for Bob' FROM opened RETURNING case_id",
            &[&line, &ada.id, &bob.id],
        )
        .await
        .unwrap()
        .get(0);
    let opened = site
        .call(
            &format!("POST /api/admin/cases/{case}/chat"),
            &moderator,
            Some(json!({"reason": "The report"})),
        )
        .await;
    assert_eq!(opened.0, 200, "{}", opened.1);
    assert_eq!(opened.1["data"]["lines"][0]["text"], "An insult for Bob");
    let entry = site.audited().await;
    assert_eq!(entry.action, "case.open_chat");
    assert!(!entry.after.to_string().contains("insult"));

    let decide = format!("POST /api/admin/cases/{case}/decision");
    let removed = || json!({"decision": "removed"});
    assert_eq!(
        site.refused(&decide, &moderator, removed()).await,
        "409 decision_not_carried_out"
    );
    let delete = format!("POST /api/admin/chat/lines/{line}/delete");
    site.change(&delete, &moderator, json!({})).await;
    assert_eq!(
        site.refused(&delete, &moderator, json!({})).await,
        "409 already_deleted"
    );
    let shown = site
        .database
        .chat_history(bob.id, channel, platform_db::ChatPage::Latest, None)
        .await
        .unwrap();
    assert!(shown.lines.is_empty(), "{shown:?}");
    site.change(&decide, &moderator, removed()).await;

    let own = site
        .database
        .send_chat_line(moderator.id, channel, "mod-correction", "My own line")
        .await
        .unwrap()
        .line
        .id;
    let remove_own = format!("POST /api/admin/chat/lines/{own}/delete");
    site.change(&remove_own, &moderator, json!({})).await;
    assert_eq!(site.audited().await.action, "chat.delete_line");
    let self_mute = format!("POST /api/admin/users/{}/mute", moderator.id);
    assert_eq!(
        site.refused(
            &self_mute,
            &moderator,
            json!({"channelId":channel, "endsAtUnix":ends})
        )
        .await,
        "403 own_account"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn public_chat_slow_mode_and_clear_stop_at_the_confirmed_message() {
    let site = Site::open().await;
    let staff = site.staff("Community", "community_mod").await;
    let ada = site.player("Ada").await;
    site.run("UPDATE users SET email_verified=TRUE").await;
    let log = "/api/admin/chat?universeId=1";
    let slow = "POST /api/admin/universes/1/chat/slow";
    let clear = "POST /api/admin/universes/1/chat/clear";
    let data = site.read(log, &staff).await;
    let rooms = data["rooms"].as_array().unwrap();
    assert_eq!(rooms.len(), 3);
    let room = rooms.iter().find(|r| r["channel"] == "global").unwrap();
    let id = room["id"].as_i64().unwrap() as i32;
    assert!(room["throughId"].is_null());
    let delay = |seconds: i32| json!({"channelId":id, "seconds":seconds});
    assert_eq!(site.refused(slow, &staff, delay(3601)).await, "400 seconds");
    site.change(slow, &staff, delay(60)).await;
    let audit = site.audited().await;
    assert_eq!(audit.action, "chat.slow_mode");
    assert_eq!(audit.after["seconds"], 60);
    let send = |text: &'static str| site.database.send_chat_line(ada.id, id, text, text);
    let first = send("earlier").await.unwrap().line.id;
    assert!(matches!(
        send("blocked").await,
        Err(platform_db::ChatError::RateLimited { .. })
    ));
    site.change(slow, &staff, delay(0)).await;
    let last = send("boundary").await.unwrap().line.id;
    let snapshot = site.read(log, &staff).await;
    assert!(snapshot["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == id && r["throughId"] == last && r["seconds"] == 0));
    let after = send("newer").await.unwrap().line.id;
    let other = rooms.iter().find(|r| r["channel"] == "help").unwrap()["id"]
        .as_i64()
        .unwrap();
    assert!(site
        .refused(clear, &staff, json!({"channelId":other, "throughId":last}))
        .await
        .starts_with("404 "));
    site.change(clear, &staff, json!({"channelId":id, "throughId":last}))
        .await;
    let audit = site.audited().await;
    assert_eq!(audit.action, "chat.clear");
    assert_eq!(audit.after["removed"], 2);
    assert!(!audit.after.to_string().contains("earlier"));
    let shown = site
        .database
        .chat_history(ada.id, id, platform_db::ChatPage::Latest, None)
        .await
        .unwrap();
    assert_eq!(shown.lines.len(), 1);
    assert_eq!(shown.lines[0].id, after);
    let evidence = site.read(log, &staff).await;
    assert!(evidence["lines"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == first && r["deleted"] == true && r["text"] == "earlier"));
}

/// The frames of one open window: events by type, and the close code.
struct Window(
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
);

impl Window {
    async fn open(address: std::net::SocketAddr, token: &str) -> Self {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
            let bearer = format!("Bearer {token}").parse().unwrap();
            request.headers_mut().insert("authorization", bearer);
            match tokio_tungstenite::connect_async(request).await {
                Ok((stream, _)) => return Self(stream),
                // The gateway takes a moment to find its place in the journal.
                Err(error) if std::time::Instant::now() > until => panic!("{error}"),
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            }
        }
    }

    /// What arrives within some seconds, until `wanted` has come.
    async fn wait_for(&mut self, wanted: &str) -> Vec<String> {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;
        let mut heard = Vec::new();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !heard.iter().any(|event| event == wanted) {
                match self.0.next().await {
                    Some(Ok(Message::Text(text))) => {
                        let frame: Value = serde_json::from_str(&text).unwrap();
                        if let Some(event) = frame["event"].as_str() {
                            let event: Value = serde_json::from_str(event).unwrap();
                            heard.push(event["eventType"].as_str().unwrap().to_string());
                        }
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let code = frame.map_or(0, |frame| u16::from(frame.code));
                        heard.push(format!("closed {code}"));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => break,
                }
            }
        })
        .await;
        heard
    }
}

/// CHT-010, ACT-002, RTM-006: what staff decide reaches the open window.
#[tokio::test(flavor = "multi_thread")]
async fn a_mute_and_a_ban_reach_an_open_window_within_seconds() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let (ada, bob) = (site.player("Ada").await, site.player("Bob").await);
    let realtime = app_realtime_gateway::build_gateway(site.db.database(), None)
        .await
        .unwrap();
    let server =
        axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(realtime.into_make_service());
    let address = server.local_addr();
    tokio::spawn(server);
    let mut hers = Window::open(address, &ada.token).await;
    let mut his = Window::open(address, &bob.token).await;

    let user = |action: &str| format!("POST /api/admin/users/{}/{action}", ada.id);
    let ends = json!({"endsAtUnix": now() + 600});
    site.change(&user("mute"), &boss, ends.clone()).await;
    let heard = hers.wait_for("chat.mute_changed").await;
    assert!(
        heard.contains(&"chat.mute_changed".to_string()),
        "{heard:?}"
    );
    site.change(&user("unmute"), &boss, json!({})).await;
    let heard = hers.wait_for("chat.mute_changed").await;
    assert!(
        heard.contains(&"chat.mute_changed".to_string()),
        "{heard:?}"
    );

    site.change(&user("block"), &boss, ends).await;
    let heard = hers.wait_for("closed 1008").await;
    assert_eq!(
        heard.last().map(String::as_str),
        Some("closed 1008"),
        "{heard:?}"
    );
    assert!(his.wait_for("anything").await.is_empty());
}

/// IDN-028 with ACT-001: a role from the groups of a provider is a role like any
/// other, below those above it and gone with its end.
#[tokio::test(flavor = "multi_thread")]
async fn a_role_from_a_provider_stays_within_its_rank() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let equal = site.staff("Equal", "game_master").await;
    let ada = site.player("Ada").await;
    let guest = site.player("Guest").await;
    let wanted = ["game_master", "superadmin"].map(str::to_string);
    let roles = site
        .database
        .sync_provider_roles(guest.id, "authentik", &wanted)
        .await
        .unwrap();
    assert_eq!(roles.held, ["game_master"]);
    let guest = site.sign_in(guest.id).await;
    site.db.open_staff_session(&guest.session).await;

    let forever = || json!({"endsAtUnix": null});
    let block = |target: &Account| format!("POST /api/admin/users/{}/block", target.id);
    for (target, expected) in [
        (&boss, "403 target_outranks"),
        (&equal, "403 target_outranks"),
        (&guest, "403 own_account"),
    ] {
        assert_eq!(
            site.refused(&block(target), &guest, forever()).await,
            expected
        );
    }
    site.change(&block(&ada), &guest, forever()).await;
    assert_eq!(site.audited().await.actor, Some(guest.id));

    // Out of the group at the provider, and so out of the role here.
    let left = site
        .database
        .sync_provider_roles(guest.id, "authentik", &[])
        .await
        .unwrap();
    assert!(left.held.is_empty());
    let unblock = format!("POST /api/admin/users/{}/unblock", ada.id);
    let (status, _) = site.call(&unblock, &guest, Some(command(json!({})))).await;
    assert!(matches!(status, 401 | 403), "{status}");
    assert!(
        site.number("SELECT COUNT(*) FROM users WHERE is_banned")
            .await
            == 1
    );
}

/// An old installation may still hold the passwords of a mail provider. They are
/// retired settings: no page, history, log or export has them, whoever asks.
#[tokio::test(flavor = "multi_thread")]
async fn old_provider_passwords_are_shown_nowhere() {
    const PASSWORD: &str = "Kept-From-Older-Days";
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    site.run(&format!(
        "UPDATE config_parameters SET current_value = '{PASSWORD}', default_value = '{PASSWORD}'
         WHERE is_secret;
         INSERT INTO config_change_history
             (parameter_id, change_kind, old_value, new_value, changed_by, change_reason)
         SELECT parameter_id, 'set', '{PASSWORD}', '{PASSWORD}', {}, 'moved'
         FROM config_parameters WHERE is_secret",
        boss.id
    ))
    .await;
    let held = format!("SELECT COUNT(*) FROM config_parameters WHERE current_value = '{PASSWORD}'");
    assert_eq!(site.number(&held).await, 5);

    let change = site
        .number("SELECT MAX(change_id)::BIGINT FROM config_change_history")
        .await;
    let key = "notifications.smtp_password";
    for (route, body) in [
        (
            "POST /api/admin/settings".to_string(),
            json!({"key": key, "value": format!("{PASSWORD}!")}),
        ),
        ("POST /api/admin/settings/reset".into(), json!({"key": key})),
        (
            "POST /api/admin/settings/reset".into(),
            json!({"category": "notifications"}),
        ),
        (
            format!("POST /api/admin/settings/history/{change}/restore"),
            json!({}),
        ),
    ] {
        let (status, answer) = site.call(&route, &boss, Some(command(body))).await;
        assert!(matches!(status, 400 | 404 | 409), "{route}: {status}");
        assert!(!answer.to_string().contains(PASSWORD), "{route}: {answer}");
    }

    let mut routes = Vec::new();
    for policy in app_admin_api::route_policies() {
        routes.push((&site.admin, policy.method, policy.path.to_string()));
    }
    for rule in ROUTE_AUTHORIZATION {
        routes.push((&site.game, rule.method, rule.path.to_string()));
    }
    for query in [
        format!("history?key={key}"),
        "history?limit=500".to_string(),
        "history".to_string(),
    ] {
        routes.push((&site.admin, "GET", format!("/api/admin/settings/{query}")));
        routes.push((&site.game, "GET", format!("/api/config/{query}")));
    }
    let mut answered = 0;
    for (router, method, path) in routes {
        if method != "GET" {
            continue;
        }
        let route = format!("GET {}", concrete(&path, boss.id));
        let (status, _, body) = Site::request(router, &route, &boss.token, None).await;
        answered += i32::from(status == StatusCode::OK);
        let body = String::from_utf8_lossy(&body);
        assert!(!body.contains(PASSWORD), "{route}");
    }
    assert!(answered > 40, "{answered}");
    let logged = format!(
        "SELECT (SELECT COUNT(*) FROM staff_audit_log AS entry WHERE entry::TEXT LIKE '%{PASSWORD}%')
              + (SELECT COUNT(*) FROM staff_commands AS entry WHERE entry::TEXT LIKE '%{PASSWORD}%')"
    );
    assert_eq!(site.number(&logged).await, 0);
}

/// ACT-013 and ACT-015 beside a merge that runs in steps: its universes keep
/// still, and the map does not shrink past what lies on it.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_merge_and_the_map_refuse_what_would_harm_them() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let mut ids = Vec::new();
    for name in ["Vega", "Lyra"] {
        let body = json!({"name": name, "speed": 3, "registrationOpen": false, "seed": null});
        let created = site.change("POST /api/admin/universes", &boss, body).await;
        let id = created["createdUniverseId"].as_i64().unwrap();
        for state in ["online", "maintenance"] {
            let route = format!("PATCH /api/admin/universes/{id}");
            let body = json!({"change": "state", "state": state});
            site.change(&route, &boss, body).await;
        }
        ids.push(id);
    }
    let merge = format!("/api/universe/{}/merge", ids[0]);
    let mut request = json!({"targetUniverseId": ids[1], "dryRun": true});
    let route = format!("PATCH {merge}");
    let (status, _, body) =
        Site::request(&site.game, &route, &boss.token, Some(request.clone())).await;
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    request["dryRun"] = json!(false);
    request["planId"] = body["data"]["plan"]["planId"].clone();
    let (status, _, body) = Site::request(&site.game, &route, &boss.token, Some(request)).await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let entry = site.audited().await;
    assert_eq!(
        (entry.action.as_str(), entry.actor),
        ("route.change", Some(boss.id))
    );

    for id in &ids {
        let route = format!("PATCH /api/admin/universes/{id}");
        for body in [
            json!({"change": "speed", "speed": 5}),
            json!({"change": "registration", "open": true}),
            json!({"change": "state", "state": "online"}),
        ] {
            let refusal = site.refused(&route, &boss, body).await;
            assert!(refusal.starts_with("409 "), "{refusal}");
            assert_eq!(site.audited().await.result, "refused");
        }
        let stop = "POST /api/admin/maintenance/stop";
        let refusal = site.refused(stop, &boss, json!({"universeId": id})).await;
        assert!(refusal.starts_with("409 "), "{refusal}");
    }
    let (status, _, _) =
        Site::request(&site.game, &format!("GET {merge}"), &boss.token, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) =
        Site::request(&site.game, &format!("DELETE {merge}"), &boss.token, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(site.audited().await.result, "done");
    let route = format!("PATCH /api/admin/universes/{}", ids[0]);
    site.change(&route, &boss, json!({"change": "speed", "speed": 5}))
        .await;

    site.run(&format!(
        "UPDATE planets SET system = 300, galaxy = 2 WHERE id = {}",
        boss.planet_id
    ))
    .await;
    let systems = "SELECT current_value::BIGINT FROM config_parameters
                   WHERE parameter_key = 'universe.max_systems'";
    let before = site.number(systems).await;
    let set = "PATCH /api/admin/settings";
    for value in [299, 100_000] {
        let body = json!({"key": "universe.max_systems", "value": value});
        assert_eq!(
            site.refused(set, &boss, body).await,
            "400 value_not_accepted"
        );
        assert_eq!(site.audited().await.result, "refused");
    }
    assert_eq!(site.number(systems).await, before);
    let body = json!({"key": "universe.max_systems", "value": 300});
    site.change(set, &boss, body).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn inactivity_is_a_private_advisory_review_of_real_activity() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let moderator = site.staff("Moderator", "mod").await;
    let user = site.player("Sleeper").await;
    let list = "/api/admin/users?search=Sleeper";
    let action = "PATCH /api/admin/settings";
    let age = |days| {
        format!(
            "UPDATE users SET created_at=now()-interval '{days} days',
            last_login=now()-interval '{days} days', last_login_at=NULL WHERE id={0};
         UPDATE auth_sessions SET last_used_at=now()-interval '{days} days' WHERE user_id={0}",
            user.id
        )
    };
    let state = || async { site.read(list, &boss).await["players"][0]["inactivity"].clone() };
    site.run(&age(100)).await;
    assert_eq!(state().await, Value::Null);
    let setting =
        |key: &str, value: &str| json!({"key": format!("auth.inactivity_{key}"),"value":value});
    assert_eq!(
        site.refused(action, &boss, setting("days", "0")).await,
        "400 value_not_accepted"
    );
    site.change(action, &boss, setting("enabled", "true")).await;
    assert_eq!(state().await, "long");
    let filter = "/api/admin/users?search=Sleeper&inactivity=long";
    assert_eq!(site.read(filter, &boss).await["players"][0]["id"], user.id);
    assert_eq!(
        site.call(&format!("GET {filter}"), &moderator, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        site.read(list, &moderator).await["players"][0]["inactivity"],
        Value::Null
    );
    for (days, expected) in [
        (90, json!("long")),
        (89, json!("inactive")),
        (30, json!("inactive")),
        (29, json!("warning")),
        (23, json!("warning")),
        (22, Value::Null),
    ] {
        site.run(&age(days)).await;
        assert_eq!(state().await, expected);
    }
    assert_eq!(site.read(filter, &boss).await["players"], json!([]));
    site.change(action, &boss, setting("days", "25")).await;
    assert_eq!(state().await, "warning");
    site.change(action, &boss, setting("warning", "0")).await;
    assert_eq!(state().await, Value::Null);
    site.run(&age(25)).await;
    site.run(&format!(
        "UPDATE users SET vacation_mode=true WHERE id={}",
        user.id
    ))
    .await;
    assert_eq!(state().await, Value::Null);
    site.change(action, &boss, setting("vacation", "false"))
        .await;
    assert_eq!(state().await, "inactive");
    site.change(action, &boss, setting("grace", "1")).await;
    site.run(&age(26)).await;
    assert_eq!(state().await, "long");
    site.run(&format!(
        "INSERT INTO staff_role_grants(user_id,role_id,reason)
         SELECT {}, id, 'test grant' FROM roles WHERE name='mod'",
        user.id
    ))
    .await;
    assert_eq!(state().await, Value::Null);
    site.change(action, &boss, setting("staff", "false")).await;
    assert_eq!(state().await, "long");
    // Pure database fixture: never contact a payment provider.
    site.run(&format!(
        "INSERT INTO payment_orders (reference, universe_id, shard_id, user_id, command_id,
            pack_code, dark_matter, amount_minor, currency, provider, mode, status, record)
         SELECT 'test-inactivity', universe_id, 'test', id, 'inactivity-paid',
            'test', 100, 100, 'EUR', 'stripe', 'live', 'paid', '{{}}'
         FROM users WHERE id={}",
        user.id
    ))
    .await;
    assert_eq!(state().await, Value::Null);
    site.change(action, &boss, setting("paid", "false")).await;
    assert_eq!(state().await, "long");
    site.run(&format!(
        "UPDATE auth_sessions SET last_used_at=now() WHERE user_id={}",
        user.id
    ))
    .await;
    assert_eq!(state().await, Value::Null);
    assert_eq!(site.read(list, &boss).await["players"][0]["warnings"], 0);
}

#[tokio::test]
async fn registration_review_queue_is_scoped_and_decisions_are_final() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let helper = site.staff("Helper", "mod").await;
    let player = site.player("Queued").await;
    let path = "/api/admin/universes/1/registrations";
    let route = format!("POST {path}");
    site.change(&route,&boss,json!({"action":"settings","announcement":"Launch this weekend","registrationOpen":true,"preregistrationOpen":false,"approvalRequired":true})).await;
    site.run(&format!(
        "UPDATE users SET registration_review='pending' WHERE id={}",
        player.id
    ))
    .await;
    let queue = site.read(path, &boss).await;
    assert_eq!(queue["approvalRequired"], true);
    assert_eq!(queue["requests"][0]["id"], player.id);
    let approve = json!({"action":"approve","userId":player.id});
    assert_eq!(
        site.call(&route, &helper, Some(command(approve.clone())))
            .await
            .0,
        403
    );
    site.change(&route, &boss, approve).await;
    assert_eq!(
        site.read(path, &boss).await["requests"][0]["status"],
        "approved"
    );
    site.refused(&route, &boss, json!({"action":"reject","userId":player.id}))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_chat_keeps_channels_and_content_inside_their_universe() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let player = site.player("Player").await;
    let member = site.player("Helper").await;
    site.run(&format!(
        "INSERT INTO universes (id,name,speed) VALUES(2,'Second',1);
        INSERT INTO staff_role_grants(user_id,role_id,universe_id,reason)
        SELECT {},id,1,'test' FROM roles WHERE name='mod'",
        member.id
    ))
    .await;
    let scoped = site.sign_in(member.id).await;
    site.db.open_staff_session(&scoped.session).await;
    let channels = "/api/admin/chat/channels";
    let create = "POST /api/admin/chat/channels";
    let request = json!({"name":"Incidents","universeId":2,"commandId":"new-room-001"});
    assert_eq!(
        site.call("GET /api/admin/chat/channels", &player, None)
            .await
            .0,
        403
    );
    assert_eq!(
        site.call(create, &scoped, Some(request.clone())).await.0,
        403
    );
    let room = site.change(create, &boss, request.clone()).await;
    assert_eq!(site.change(create, &boss, request).await, room);
    let id = room["channel"]["id"].as_i64().unwrap();
    let post = format!("POST {channels}/{id}/lines");
    let get = format!("GET {channels}/{id}/lines");
    let message = json!({"commandId":"message-001","text":"confidential contents"});
    let sent = site.change(&post, &boss, message.clone()).await;
    assert_eq!(sent["line"]["mine"], true);
    assert_eq!(site.change(&post, &boss, message.clone()).await, sent);
    assert_eq!(
        site.call(
            &post,
            &boss,
            Some(json!({"commandId":"message-001","text":"changed"}))
        )
        .await
        .0,
        409
    );
    assert_eq!(site.call(&get, &player, None).await.0, 403);
    assert_eq!(site.call(&get, &scoped, None).await.0, 404);
    assert_eq!(site.call(&post, &scoped, Some(message)).await.0, 403);
    assert_eq!(
        site.number(
            "SELECT count(*) FROM staff_audit_log a WHERE a::text LIKE '%confidential contents%'"
        )
        .await,
        0
    );
    assert_eq!(
        site.number("SELECT count(*) FROM chat_messages WHERE message='confidential contents'")
            .await,
        0
    );
    let change = |id: i64, revision: i32, archived: bool| json!({"universeId":2,"edit":{"id":id,"name":"Dispatch","revision":revision,"archived":archived}});
    assert_eq!(
        site.call(create, &scoped, Some(change(id, 1, true)))
            .await
            .0,
        403
    );
    assert_eq!(
        site.call(create, &boss, Some(change(200, 1, true))).await.0,
        404
    );
    assert_eq!(
        site.call(create, &boss, Some(change(101, 1, true))).await.0,
        404
    );
    let archived = site.change(create, &boss, change(id, 1, true)).await;
    assert_eq!(archived["channel"]["revision"], 2);
    assert_eq!(archived["channel"]["name"], "Dispatch");
    assert_eq!(
        site.change(create, &boss, change(id, 1, true)).await,
        archived
    );
    assert_eq!(
        site.call(create, &boss, Some(change(id, 1, false))).await.0,
        409
    );
    assert_eq!(
        site.call(
            &post,
            &boss,
            Some(json!({"commandId":"message-002","text":"late"}))
        )
        .await
        .0,
        409
    );
    assert_eq!(
        site.read(&format!("{channels}/{id}/lines"), &boss).await["lines"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        site.change(create, &boss, change(id, 2, false)).await["channel"]["archived"],
        false
    );
    let rooms = site.read(channels, &scoped).await;
    assert_eq!(rooms["channels"].as_array().unwrap().len(), 1);
    assert_eq!(rooms["scopes"][0]["canCreate"], false);
    assert_eq!(rooms["channels"][0]["isGeneral"], true);
    let general = format!("{channels}/{}/lines", rooms["channels"][0]["id"]);
    let own = site
        .change(&format!("POST {general}"), &scoped, json!({"text":"hello"}))
        .await;
    assert_eq!(own["line"]["name"], "Helper");
    let lines = site.read(&general, &boss).await;
    assert_eq!(lines["lines"][0]["mine"], false);
    site.run(&format!(
        "INSERT INTO staff_chat_lines(scope_id,channel_id,user_id,command_id,text)
        SELECT 1,100,{},i::text,i::text FROM generate_series(1,510) i",
        boss.id
    ))
    .await;
    let latest = site.read(&general, &scoped).await;
    assert_eq!(latest["lines"].as_array().unwrap().len(), 50);
    assert_eq!(latest["lines"][0]["text"], "461");
    assert_eq!(latest["lines"][49]["text"], "510");
    let page = site
        .read(&format!("{general}?after={}", own["line"]["id"]), &scoped)
        .await;
    assert_eq!(page["lines"][0]["text"], "11");
    assert_eq!(page["hasMore"], true);
    assert_eq!(
        site.call(
            &format!("POST {general}"),
            &boss,
            Some(command(json!({"text":"more"})))
        )
        .await
        .0,
        409
    );
}

#[tokio::test]
async fn superadmin_verifies_only_the_reviewed_address_with_a_fresh_proof_and_reason() {
    let mut site = Site::open().await;
    let key = platform_db::CommunicationEvidenceKey::new(vec![7; 32]).unwrap();
    site.admin = app_admin_api::build_router(
        AppState::new(site.database.clone()).with_evidence_key(Some(key)),
    );
    let owner = site.staff("Owner", "superadmin").await;
    let helper = site.staff("Helper", "super_game_master").await;
    let pilot = site.player("Pilot").await;
    site.run(&format!(
        "UPDATE users SET email_verified=FALSE WHERE id={}",
        pilot.id
    ))
    .await;
    let path = format!("/api/admin/users/{}", pilot.id);
    let route = format!("POST {path}/verify-email");
    assert_eq!(site.read(&path, &owner).await["canVerifyEmail"], true);
    let attempt = command(
        json!({"expectedEmail":"pilot@example.test","reason":"Confirmed via support case 55"}),
    );
    assert_eq!(
        site.refused(&route, &helper, attempt.clone()).await,
        "403 permission_denied"
    );
    assert_eq!(
        site.refused(
            &route,
            &owner,
            json!({"expectedEmail":"other@example.test"})
        )
        .await,
        "409 changed_meanwhile"
    );
    assert_eq!(
        site.refused(
            &route,
            &owner,
            json!({"expectedEmail":"pilot@example.test","reason":"  "})
        )
        .await,
        "400 reason_required"
    );
    site.sql.execute("UPDATE auth_sessions SET authenticated_at=now()-INTERVAL '6 minutes' WHERE session_id=$1", &[&owner.session]).await.unwrap();
    assert_eq!(
        site.refused(&route, &owner, attempt.clone()).await,
        "403 step_up_required"
    );
    site.sql
        .execute(
            "UPDATE auth_sessions SET authenticated_at=now() WHERE session_id=$1",
            &[&owner.session],
        )
        .await
        .unwrap();
    for _ in 0..2 {
        assert_eq!(
            site.change(&route, &owner, attempt.clone()).await["emailVerified"],
            true
        );
    }
    let audit = site.audited().await;
    assert_eq!(audit.action, "player.email_verified");
    assert_eq!(
        audit.reason.as_deref(),
        Some("Confirmed via support case 55")
    );
    assert_eq!(audit.before, json!({"emailVerified":false}));
    assert_eq!(audit.after, json!({"emailVerified":true}));
    assert_eq!(site.number("SELECT COUNT(*) FROM communication_verified_contacts WHERE verification_method='admin_override' AND version=1").await,1);
    let result = site.read(&path, &owner).await;
    assert_eq!(result["personal"]["emailVerified"], true);
    let verification = &result["personal"]["verification"];
    assert!(verification["emailAtUnix"].as_i64().unwrap() > 0);
    assert_eq!(verification["passkeys"], 0);
    assert_eq!(verification["phoneVerified"], false);
    assert!(verification["phoneAtUnix"].is_null());
    assert_eq!(result["canVerifyEmail"], false);
}

#[tokio::test]
async fn research_corrections_are_audited_scored_and_preserve_live_orders() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let pilot = site.player("Pilot").await;
    let path = format!("/api/admin/users/{}", pilot.id);
    let route = format!("POST {path}/research");
    assert!(site.read(&path, &boss).await["researchOptions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|key| key == "energy_technology"));
    let set = |from: i32, to: i32| json!({"technology":"energy_technology","expectedLevel":from,"level":to});
    let score = format!(
        "SELECT research_score FROM player_scores WHERE user_id={}",
        pilot.id
    );
    let level = format!(
        "SELECT energy_technology::BIGINT FROM research WHERE user_id={}",
        pilot.id
    );
    let initial = site.number(&score).await;
    let body = command(set(0, 3));
    for _ in 0..2 {
        assert_eq!(site.change(&route, &boss, body.clone()).await["level"], 3);
    }
    assert_eq!(site.audited().await.action, "player.research");
    assert_eq!(site.number(&level).await, 3);
    assert!(site.number(&score).await > initial);
    assert_eq!(
        site.refused(&route, &boss, set(0, 1)).await,
        "409 changed_meanwhile"
    );
    assert_eq!(site.refused(&route, &boss, set(3, -1)).await, "400 level");
    site.run(&format!("INSERT INTO research_queue(user_id,planet_id,research_type,level,end_time,metal_cost,crystal_cost,deuterium_cost,status)
        VALUES ({},{},'energy_technology',4,now()+interval '1 hour',0,1,1,'queued')",pilot.id,pilot.planet_id)).await;
    assert_eq!(
        site.refused(&route, &boss, set(3, 0)).await,
        "409 orders_running"
    );
    assert_eq!(site.number(&level).await, 3);
    site.run(&format!(
        "UPDATE research_queue SET status='cancelled' WHERE status='queued' AND user_id={}",
        pilot.id
    ))
    .await;
    site.change(&route, &boss, set(3, 0)).await;
    assert_eq!(site.number(&level).await, 0);
    assert_eq!(site.number(&score).await, initial);
    assert_eq!(
        site.notices(pilot.id).await,
        ["research_adjusted", "research_adjusted"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_building_orders_match_site_and_level_and_use_normal_refunds() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let ada = site.player("Ada").await;
    let path = format!("/api/admin/users/{}", ada.id);
    let add = format!("POST {path}/buildings/queue");
    let cancel = format!("POST {path}/buildings/cancel");
    site.run(&format!("UPDATE planets SET metal=1000,crystal=1000,deuterium=1000,metal_mine=0,last_resource_update=now() WHERE id={}",ada.planet_id)).await;
    let moon:i32=site.sql.query_one("INSERT INTO moons (planet_id,user_id,universe_id,name,diameter,total_fields,metal,crystal,deuterium) VALUES ($1,$2,1,'Moon',5000,1,100000,100000,100000) RETURNING id",&[&ada.planet_id,&ada.id]).await.unwrap().get(0);
    assert_eq!(
        site.refused(
            &add,
            &boss,
            json!({"planetId":ada.planet_id,"building":"metal_mine","level":2})
        )
        .await,
        "409 state_changed"
    );
    for (field, id, building) in [
        ("planetId", ada.planet_id, "metal_mine"),
        ("moonId", moon, "lunar_base"),
    ] {
        let request = command(json!({(field):id,"building":building,"level":1}));
        site.change(&add, &boss, request.clone()).await;
        site.change(&add, &boss, request).await;
        let detail = site.read(&path, &boss).await;
        let orders = detail["orders"].as_array().unwrap();
        assert_eq!(orders.len(), 1);
        let order = &orders[0];
        assert_eq!(order["planetId"], ada.planet_id);
        assert_eq!(order[field], id);
        assert_eq!(order["item"], building);
        assert_eq!(order["targetLevel"], 1);
        assert!(order["durationSeconds"].as_i64().unwrap() > 0);
        let wrong = if field == "planetId" {
            json!({"moonId":moon})
        } else {
            json!({"planetId":ada.planet_id})
        };
        let mut bad = wrong;
        bad["orderId"] = order["orderId"].clone();
        assert_eq!(site.refused(&cancel, &boss, bad).await, "404 not_found");
        site.change(
            &cancel,
            &boss,
            json!({(field):id,"orderId":order["orderId"]}),
        )
        .await;
        assert!(
            site.audited().await.after["refund"]["metal"]
                .as_i64()
                .unwrap()
                > 0
        );
    }
}

#[tokio::test]
async fn leaderboard_visibility_is_audited_scoped_and_available_for_bots() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let helper = site.staff("Helper", "mod").await;
    let pilot = site.player("Pilot").await;
    let bot = site.player("Robot").await;
    site.run(&format!(
        "UPDATE users SET is_bot=true,show_bot_badge=false WHERE id={}",
        bot.id
    ))
    .await;
    for id in [pilot.id, bot.id, boss.id] {
        let path = format!("/api/admin/users/{id}");
        let route = format!("POST {path}/leaderboard");
        let before = site.read(&path, &boss).await;
        assert_eq!(before["leaderboardHidden"], false);
        assert_eq!(before["canManageLeaderboard"], true);
        let change = command(json!({"hidden":true}));
        assert_eq!(
            site.call(&route, &helper, Some(change.clone())).await.0,
            403
        );
        site.refused(&route, &boss, json!({"hidden":true,"reason":""}))
            .await;
        for _ in 0..2 {
            let result = site.change(&route, &boss, change.clone()).await;
            assert_eq!(result["leaderboardHidden"], true);
        }
        let audit = site.audited().await;
        assert_eq!(audit.action, "player.leaderboard_visibility");
        assert_eq!(audit.before["leaderboardHidden"], false);
        assert_eq!(audit.after["leaderboardHidden"], true);
        assert_eq!(site.read(&path, &boss).await["leaderboardHidden"], true);
        assert_eq!(
            site.number(&format!(
                "SELECT COUNT(*) FROM leaderboard_accounts WHERE user_id={id}"
            ))
            .await,
            0
        );
        let list = site.read("/api/admin/users", &boss).await;
        let found = list["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap();
        assert_eq!(found["leaderboardHidden"], true);
        assert_eq!(
            site.refused(&route, &boss, json!({"hidden":true})).await,
            "409 no_change"
        );
        assert_eq!(
            site.change(&route, &boss, json!({"hidden":false})).await["leaderboardHidden"],
            false
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn universe_notices_are_scoped_bounded_and_audited() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let helper = site.staff("Helper", "mod").await;
    let pilot = site.player("Pilot").await;
    let route = "PATCH /api/admin/universes/1";
    let created = site
        .change(
            "POST /api/admin/universes",
            &boss,
            json!({"name":"Argo","speed":2,"registrationOpen":false}),
        )
        .await;
    let other = format!(
        "PATCH /api/admin/universes/{}",
        created["createdUniverseId"]
    );
    let publish =
        json!({"change":"publish","mode":"feed","text":{"en-US":"Explore"},"playerIds":[pilot.id]});
    assert_eq!(
        site.call(route, &helper, Some(command(publish.clone())))
            .await
            .0,
        403
    );
    site.refused(&other, &boss, publish.clone()).await;
    for (field, invalid) in [
        ("mode", json!("unknown")),
        ("text", json!({})),
        ("playerIds", json!([pilot.id, pilot.id])),
        ("playerIds", json!(vec![pilot.id; 101])),
    ] {
        let mut bad = publish.clone();
        bad[field] = invalid;
        site.refused(route, &boss, bad).await;
    }
    let body = command(publish.clone());
    for _ in 0..2 {
        site.change(route, &boss, body.clone()).await;
    }
    let audit = site.audited().await;
    assert_eq!(audit.action, "universe.publish");
    assert_eq!(audit.after["playerCount"], 1);
    assert!(audit.after.get("playerIds").is_none());
    let listed = site.read("/api/admin/universes", &boss).await;
    let notices = &listed["universes"][0]["notices"];
    assert_eq!(notices.as_array().unwrap().len(), 1);
    let id = notices[0]["id"].as_i64().unwrap();
    assert_eq!(notices[0]["playerIds"], json!([pilot.id]));
    assert_eq!(notices[0]["text"], publish["text"]);
    assert_eq!(notices[0]["mode"], "feed");
    assert!(notices[0]["createdAt"].as_i64().unwrap() > 0);
    assert_eq!(listed["universes"][1]["notices"], json!([]));
    let withdraw = json!({"change":"withdraw","noticeId":id});
    site.refused(&other, &boss, withdraw.clone()).await;
    site.change(route, &boss, withdraw.clone()).await;
    let audit = site.audited().await;
    assert_eq!(audit.action, "universe.withdraw");
    assert_eq!(audit.before["id"], id);
    site.refused(route, &boss, withdraw).await;
    assert_eq!(
        site.read("/api/admin/universes", &boss).await["universes"][0]["notices"],
        json!([])
    );
    for n in 0..20 {
        let mode = if n % 2 == 0 { "fixed" } else { "dismissible" };
        site.change(route,&boss,json!({"change":"publish","mode":mode,"playerIds":[],"text":{"en-US":format!("Message {n}")}})).await;
    }
    assert_eq!(
        site.refused(route, &boss, publish).await,
        "409 notice_limit"
    );
}

#[tokio::test]
async fn support_cases_escalate_only_to_independent_administrators() {
    let site = Site::open().await;
    let boss = site.staff("Orion", "superadmin").await;
    let reviewer = site.staff("Rigel", "superadmin").await;
    let pilot = site.player("Pilot").await;
    let other = site.player("Second").await;
    let universe = site
        .number(&format!(
            "SELECT universe_id FROM users WHERE id={}",
            pilot.id
        ))
        .await;
    let send = "POST /api/support/cases";
    let inbox = format!("/api/admin/support/cases?universeId={universe}&status=open");
    let submit = |body: Value| Site::request(&site.game, send, &pilot.token, Some(body));
    for body in [
        json!({"category":"suggestion","details":"  "}),
        json!({"category":"moderator_report","details":"missing moderator"}),
        json!({"category":"resolution_report","details":"missing decision"}),
        json!({"category":"appeal","subject":"other","details":"wrong topic"}),
    ] {
        assert_eq!(submit(body).await.0, 400);
    }
    let (_, _, bytes) = submit(json!({"category":"suggestion","details":"Add a filter."})).await;
    let original = serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["case"]["id"]
        .as_i64()
        .unwrap();
    let appeal =
        json!({"category":"appeal","relatedCaseId":original,"details":"Please reconsider."});
    assert_eq!(submit(appeal.clone()).await.0, 400);
    let resolve =
        json!({"universeId":universe,"status":"resolved","response":"Thanks for the suggestion."});
    site.change(
        &format!("POST /api/admin/support/cases/{original}"),
        &boss,
        resolve.clone(),
    )
    .await;
    assert_eq!(
        Site::request(&site.game, send, &other.token, Some(appeal.clone()))
            .await
            .0,
        400
    );
    for body in [
        appeal,
        json!({"category":"resolution_report","relatedCaseId":original,"details":"The reply missed my issue."}),
        json!({"category":"moderator_report","moderatorName":"orion","details":"Please review this warning."}),
    ] {
        let (status, _, bytes) = submit(body.clone()).await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&bytes));
        let receipt = serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["case"].clone();
        assert_eq!(receipt["subject"], body["category"]);
        assert!(receipt.get("excludedReviewers").is_none());
        let id = receipt["id"].as_i64().unwrap();
        assert_eq!(site.read(&inbox, &boss).await["cases"], json!([]));
        assert_eq!(site.read(&inbox, &reviewer).await["cases"][0]["id"], id);
        let path = format!("POST /api/admin/support/cases/{id}");
        assert_eq!(
            site.call(&path, &boss, Some(command(resolve.clone())))
                .await
                .0,
            403
        );
        site.change(&path, &reviewer, resolve.clone()).await;
    }
}

#[tokio::test]
async fn support_cases_have_private_receipts_and_audited_replies() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let helper = site.staff("Helper", "mod").await;
    let customer = site.player("Pilot").await;
    let other = site.player("Second").await;
    site.run(&format!("UPDATE users SET email_verified=TRUE WHERE id={0};
        INSERT INTO payment_orders (reference,universe_id,shard_id,user_id,command_id,pack_code,dark_matter,amount_minor,currency,provider,mode,status,record)
        SELECT 'support-test',universe_id,'test',id,'support-paid','test',100,100,'EUR','stripe','live','paid','{{}}' FROM users WHERE id={0}",customer.id)).await;
    let order = site
        .number("SELECT id FROM payment_orders WHERE reference='support-test'")
        .await;
    let universe = site
        .number(&format!(
            "SELECT universe_id FROM users WHERE id={}",
            customer.id
        ))
        .await;
    let send = "POST /api/support/cases";
    let declaration = json!({"category":"withdrawal","orderId":order,"fullName":"Alex Pilot","confirmationEmail":"pilot@example.test","details":"I withdraw.\nPlease confirm."});
    for (who, body) in [
        (&other, declaration.clone()),
        (
            &customer,
            json!({"category":"withdrawal","fullName":"Alex","confirmationEmail":"pilot@example.test"}),
        ),
        (&customer, json!({"category":"unknown"})),
        (&customer, json!({"category":"sales","subject":"access"})),
        (
            &customer,
            json!({"category":"refund","subject":"payment_error"}),
        ),
    ] {
        assert_eq!(
            Site::request(&site.game, send, &who.token, Some(body))
                .await
                .0,
            400
        );
    }
    let (status, _, bytes) =
        Site::request(&site.game, send, &customer.token, Some(declaration.clone())).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&bytes));
    let case = serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["case"].clone();
    assert_eq!(case["details"], declaration["details"]);
    assert_eq!(case["acknowledgedAt"], case["submittedAt"]);
    assert_eq!(case["subject"], "withdrawal");
    assert_eq!(
        case["dueAt"].as_i64().unwrap() - case["submittedAt"].as_i64().unwrap(),
        14 * 86400
    );
    let id = case["id"].as_i64().unwrap();
    let (_, _, bytes) = Site::request(&site.game, send, &customer.token, Some(declaration)).await;
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["case"],
        case
    );
    let mail_count = site
        .number("SELECT count(*) FROM communication_outbox WHERE template_key='withdrawal_receipt'")
        .await;
    assert_eq!(
        mail_count,
        i64::from(platform_db::CommunicationEvidenceKey::from_env().is_ok())
    );
    assert_eq!(case["emailQueued"], mail_count == 1);
    let inbox = format!("/api/admin/support/cases?universeId={universe}&status=open");
    assert_eq!(
        site.call(&format!("GET {inbox}"), &helper, None).await.0,
        403
    );
    let listed = site.read(&inbox, &boss).await;
    assert_eq!(listed["cases"][0]["id"], id);
    assert_eq!(listed["cases"][0]["subject"], "withdrawal");
    let path = format!("POST /api/admin/support/cases/{id}");
    let update = json!({"universeId":universe,"status":"resolved","response":"Your declaration is on file."});
    assert_eq!(
        site.call(&path, &helper, Some(command(update.clone())))
            .await
            .0,
        403
    );
    assert_ne!(
        site.call(
            &path,
            &boss,
            Some(command(
                json!({"universeId":universe,"status":"resolved","response":""})
            ))
        )
        .await
        .0,
        200
    );
    let result = site.change(&path, &boss, update.clone()).await;
    assert_eq!(result["case"]["response"], update["response"]);
    let audit = site.audited().await;
    assert_eq!(audit.action, "support.answer");
    assert_eq!(audit.before["status"], "open");
    assert_eq!(audit.after["status"], "resolved");
    assert!(!audit.after.to_string().contains("declaration"));
    assert_eq!(
        site.number(
            "SELECT count(*) FROM payment_orders WHERE status='paid' AND reference='support-test'"
        )
        .await,
        1
    );
    for who in [&customer, &other] {
        let (status, _, bytes) =
            Site::request(&site.game, "GET /api/support/cases", &who.token, None).await;
        assert_eq!(status, 200);
        let rows = serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["cases"].clone();
        if who.id == other.id {
            assert_eq!(rows, json!([]));
        } else {
            assert_eq!(rows[0]["details"], case["details"]);
            assert_eq!(rows[0]["response"], update["response"]);
        }
    }
    for kind in ["privacy", "nonconformity", "refund", "other"] {
        let (status, _, bytes) = Site::request(
            &site.game,
            send,
            &customer.token,
            Some(json!({"category":kind})),
        )
        .await;
        assert_eq!(status, 200);
        let case = serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["case"].clone();
        assert_eq!(case["dueAt"].is_null(), kind == "other");
        let subject = if matches!(kind, "privacy" | "other") {
            "other"
        } else {
            kind
        };
        assert_eq!(case["subject"], subject);
    }
    let mut ids = std::collections::BTreeSet::new();
    for (category, subject) in [
        ("sales", "payment_error"),
        ("sales", "duplicate_charge"),
        ("privacy", "access"),
        ("abuse", "spam"),
        ("other", "technical"),
    ] {
        let body = json!({"category":category,"subject":subject});
        let (status, _, bytes) =
            Site::request(&site.game, send, &customer.token, Some(body.clone())).await;
        assert_eq!(status, 200, "{category} {subject}");
        let case = serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["case"].clone();
        assert_eq!(case["subject"], subject);
        assert!(ids.insert(case["id"].as_i64().unwrap()));
        if category == "sales" {
            assert_eq!(
                case["dueAt"].as_i64().unwrap() - case["submittedAt"].as_i64().unwrap(),
                14 * 86400
            );
            let (_, _, bytes) = Site::request(&site.game, send, &customer.token, Some(body)).await;
            assert_eq!(
                serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["case"],
                case
            );
        }
    }
    let error = site
        .sql
        .execute(
            "UPDATE support_cases SET subject='harassment' WHERE id=$1",
            &[&id],
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.as_db_error().unwrap().constraint(),
        Some("support_cases_subject_check")
    );
    // The previous release writes no subject column on a rollback.
    let legacy = site.sql.query("INSERT INTO support_cases (user_id,universe_id,category,contract,full_name,confirmation_email)
        SELECT $1,$2,kind,'Original contract','Alex Pilot','pilot@example.test'
        FROM unnest(ARRAY['withdrawal','refund','nonconformity','privacy','other']) AS kind RETURNING category,subject",
        &[&other.id,&universe]).await.unwrap();
    assert_eq!(legacy.len(), 5);
    for row in legacy {
        let category: &str = row.get(0);
        assert_eq!(
            row.get::<_, &str>(1),
            if category == "privacy" {
                "other"
            } else {
                category
            }
        );
    }
    let error = site.sql.execute("INSERT INTO support_cases (user_id,universe_id,category,subject) VALUES ($1,$2,'refund','other')",
        &[&other.id,&universe]).await.unwrap_err();
    assert_eq!(
        error.as_db_error().unwrap().constraint(),
        Some("support_cases_subject_check")
    );
    // Changing the account address revokes the existing session. Do this last.
    if let Ok(evidence) = platform_db::CommunicationEvidenceKey::from_env() {
        use platform_db::{
            CommunicationActor, CommunicationChannel, DeliveryContent, DeliveryDecision,
            COMMUNICATION_SCOPE_DISPATCH,
        };
        let actor = CommunicationActor::authenticated_service(
            "service:email-test",
            universe,
            [COMMUNICATION_SCOPE_DISPATCH],
        )
        .unwrap();
        let jobs = site
            .database
            .claim_communications(
                universe,
                CommunicationChannel::Email,
                "receipt-test",
                20,
                60,
                &actor,
                &evidence,
            )
            .await
            .unwrap();
        let job = jobs
            .iter()
            .find(|job| job.template_key == "withdrawal_receipt")
            .unwrap();
        let DeliveryDecision::Send(mail) = site
            .database
            .prepare_delivery(job, &actor, &evidence)
            .await
            .unwrap()
        else {
            panic!("missing receipt")
        };
        assert!(
            matches!(mail.content,DeliveryContent::Withdrawal { id: receipt, order: Some(payment), .. } if receipt==id && payment==order)
        );
        site.run(&format!(
            "BEGIN;
             SELECT set_config('app.communication_actor_subject_hmac',repeat('a',64),TRUE);
             SELECT set_config('app.communication_change_reason','test.email',TRUE);
             UPDATE users SET email='moved@example.test' WHERE id={0};
             UPDATE users SET email_verified=TRUE WHERE id={0};
             COMMIT;",
            customer.id
        ))
        .await;
        assert!(matches!(
            site.database
                .prepare_delivery(job, &actor, &evidence)
                .await
                .unwrap(),
            DeliveryDecision::Suppress("receipt_missing")
        ));
    }
}
