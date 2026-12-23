//! ADM-014 for refusals: every staff route that refuses an account leaves an
//! entry, in the admin API, the gateway, the bot API and the live service, and
//! no account can fill the log.

use std::time::Duration;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::authorization::{ActorPolicy, ROUTE_AUTHORIZATION};
use platform_auth::BOT_STAFF_ROUTES;
use platform_db::{AccountCreateInput, AuthSessionCreateInput, Database};
use platform_testkit::TestDatabase;
use reqwest::Method;
use tokio_postgres::Client;

fn serve(router: axum::Router) -> String {
    let server = axum::Server::bind(&([127, 0, 0, 1], 0).into())
        .serve(router.into_make_service_with_connect_info::<std::net::SocketAddr>());
    let address = server.local_addr();
    tokio::spawn(async move { server.await.unwrap() });
    format!("http://{address}")
}

struct Account {
    id: i32,
    session: String,
    token: String,
}

struct Site {
    db: TestDatabase,
    database: Database,
    sql: Client,
    http: reqwest::Client,
    admin: String,
    gateway: String,
    bots: String,
    realtime: String,
    /// `API_GATEWAY_URL` belongs to the process.
    _turn: tokio::sync::MutexGuard<'static, ()>,
}

impl Site {
    async fn open() -> Self {
        static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let turn = TURN.lock().await;
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        std::env::set_var("UNIVERSUS_ENV", "development");
        let db = TestDatabase::create().await;
        let database = db.database();
        let gateway = serve(app_api_gateway::routes::build_router_with_dependencies(
            "app-api-gateway",
            Some(database.clone()),
            AccountRepository::from_environment(Some(database.clone())),
        ));
        std::env::set_var("API_GATEWAY_URL", &gateway);
        Self {
            sql: db.client().await,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap(),
            admin: serve(app_admin_api::build_router(
                app_admin_api::state::AppState::new(database.clone()),
            )),
            bots: serve(app_bot_api::build_router()),
            realtime: serve(
                app_realtime_gateway::build_gateway(database.clone(), None)
                    .await
                    .unwrap(),
            ),
            gateway,
            database,
            db,
            _turn: turn,
        }
    }

    async fn player(&self, name: &str) -> Account {
        let account = self
            .database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{name}@example.test"),
                password_hash: "!test!".to_string(),
            })
            .await
            .unwrap();
        self.sign_in(account.id.parse().unwrap()).await
    }

    async fn staff(&self, name: &str, role: &str) -> Account {
        let player = self.player(name).await;
        self.db.grant_staff_role(player.id, role).await;
        let account = self.sign_in(player.id).await;
        self.db.open_staff_session(&account.session).await;
        account
    }

    async fn sign_in(&self, id: i32) -> Account {
        let session = platform_auth::generate_secure_id();
        let issue = self
            .database
            .create_auth_session(AuthSessionCreateInput {
                account_id: id.to_string(),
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
        Account { id, session, token }
    }

    async fn status(&self, service: &str, route: &str, account: &Account) -> u16 {
        self.answer_to(service, route, account, "{}")
            .await
            .unwrap()
            .as_u16()
    }

    async fn answer_to(
        &self,
        service: &str,
        route: &str,
        account: &Account,
        body: &str,
    ) -> reqwest::Result<reqwest::StatusCode> {
        let (method, path) = route.split_once(' ').unwrap();
        self.http
            .request(
                Method::from_bytes(method.as_bytes()).unwrap(),
                format!("{service}{path}"),
            )
            .bearer_auth(&account.token)
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map(|response| response.status())
    }

    async fn count(&self, condition: &str) -> i64 {
        self.sql
            .query_one(
                &format!("SELECT COUNT(*) FROM staff_audit_log WHERE {condition}"),
                &[],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn run(&self, sql: &str) {
        self.sql.batch_execute(sql).await.unwrap();
    }

    /// Asks for each route once and returns those that left no entry, or more
    /// than one.
    async fn unrecorded(
        &self,
        service: &str,
        prefix: &str,
        routes: &[String],
        account: &Account,
    ) -> Vec<String> {
        let mut wrong = Vec::new();
        for route in routes {
            let status = self.status(service, route, account).await;
            let entries = self
                .count(&format!(
                    "actor_user_id = {} AND result = 'refused' AND action = 'route.refused'
                       AND target_id = '{prefix}{route}'",
                    account.id
                ))
                .await;
            if (status, entries) != (403, 1) {
                wrong.push(format!(
                    "{prefix}{route}: status {status}, {entries} entries"
                ));
            }
        }
        wrong
    }
}

/// `:id` and the like become a number.
fn filled(method: &str, path: &str) -> String {
    let path: Vec<&str> = path
        .split('/')
        .map(|part| if part.starts_with(':') { "7" } else { part })
        .collect();
    format!("{method} {}", path.join("/"))
}

fn gateway_staff_routes() -> Vec<String> {
    ROUTE_AUTHORIZATION
        .iter()
        .filter(|rule| {
            matches!(
                rule.policy,
                ActorPolicy::Admin | ActorPolicy::SuperAdmin | ActorPolicy::AdminOrService { .. }
            )
        })
        .map(|rule| filled(rule.method, rule.path))
        .collect()
}

fn admin_routes() -> Vec<String> {
    app_admin_api::route_policies()
        .iter()
        .filter(|route| route.policy != app_admin_api::auth::AdminPolicy::Public)
        .map(|route| filled(route.method, route.path))
        .collect()
}

fn bot_routes() -> Vec<String> {
    BOT_STAFF_ROUTES
        .iter()
        .map(|(method, path)| filled(method, path))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_refused_staff_route_leaves_one_entry_with_the_account() {
    let site = Site::open().await;
    let player = site.player("Curious").await;
    let moderator = site.staff("Moderator", "mod").await;
    let (gateway, admin, bots) = (gateway_staff_routes(), admin_routes(), bot_routes());
    let known = (gateway.len(), admin.len());
    // Achievements are given on the admin site only (ACT-021), so the gateway has
    // one route less and the admin service more. Four routes about shards, which
    // only answered "not implemented", are gone from the gateway, and so are the
    // figures about use, which are on the admin site.
    assert!(known.0 >= 38 && known.1 >= 197, "{known:?}");
    assert_eq!(bots.len(), 3);
    let live = [
        "GET /api/realtime/events/recent".to_string(),
        "POST /api/realtime/publish".to_string(),
    ];
    let mut wrong = Vec::new();
    for account in [&player, &moderator] {
        wrong.extend(site.unrecorded(&site.gateway, "", &gateway, account).await);
        wrong.extend(site.unrecorded(&site.bots, "bots: ", &bots, account).await);
        wrong.extend(
            site.unrecorded(&site.realtime, "realtime: ", &live, account)
                .await,
        );
    }
    wrong.extend(site.unrecorded(&site.admin, "", &admin, &player).await);
    assert!(wrong.is_empty(), "{wrong:#?}");
    // What the moderator is refused in the admin API was on record before.
    let entry = site
        .sql
        .query_one(
            "SELECT refusal, actor_roles, client_address, source FROM staff_audit_log
             WHERE actor_user_id = $1 ORDER BY id LIMIT 1",
            &[&moderator.id],
        )
        .await
        .unwrap();
    assert_eq!(entry.get::<_, &str>(0), "permission_denied");
    assert_eq!(entry.get::<_, Vec<String>>(1), ["mod"]);
    assert_eq!(entry.get::<_, &str>(2), "127.0.0.1");
    assert_eq!(entry.get::<_, &str>(3), "admin");
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_that_may_not_even_play_are_recorded_too() {
    let site = Site::open().await;
    let (config, bots, own) = (
        "GET /api/config/parameters",
        "GET /api/admin/bots",
        "GET /api/admin/users",
    );
    let restricted = site.player("Restricted").await;
    let overdue = site.player("Overdue").await;
    site.run(&format!(
        "UPDATE users SET verification_due_at = now() - interval '1 day' WHERE id = {};
         ALTER TABLE users DISABLE TRIGGER USER;
         UPDATE users SET privacy_restriction_active = TRUE WHERE id = {};
         ALTER TABLE users ENABLE TRIGGER USER",
        overdue.id, restricted.id
    ))
    .await;
    for (account, code) in [
        (&restricted, "account_restricted"),
        (&overdue, "verification_required"),
    ] {
        for (service, route, prefix) in [
            (&site.gateway, config, ""),
            (&site.bots, bots, "bots: "),
            (&site.admin, own, ""),
        ] {
            assert_eq!(site.status(service, route, account).await, 403, "{route}");
            let entries = site
                .count(&format!(
                    "actor_user_id = {} AND target_id = '{prefix}{route}'",
                    account.id
                ))
                .await;
            assert_eq!(entries, 1, "{code} {route}");
        }
        let named = format!("actor_user_id = {} AND refusal = '{code}'", account.id);
        assert!(site.count(&named).await >= 1, "{code}");
    }

    // A look at somebody's game is staff, not the player who is looked at.
    let boss = site.staff("Boss", "superadmin").await;
    let seen = site.player("Seen").await;
    let started: serde_json::Value = serde_json::from_slice(
        &site
            .http
            .post(format!("{}/api/admin/users/{}/view", site.admin, seen.id))
            .bearer_auth(&boss.token)
            .header("content-type", "application/json")
            .body(r#"{"commandId": "view-for-refusal", "reason": "A complaint"}"#)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap(),
    )
    .unwrap();
    let opened: serde_json::Value = serde_json::from_slice(
        &site
            .http
            .post(format!("{}/api/auth/staff-view/open", site.gateway))
            .header("content-type", "application/json")
            .body(serde_json::json!({"code": started["data"]["code"], "universeId": 1}).to_string())
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap(),
    )
    .unwrap();
    let view = Account {
        id: seen.id,
        session: String::new(),
        token: opened["data"]["accessToken"].as_str().unwrap().to_string(),
    };
    assert_eq!(site.status(&site.gateway, config, &view).await, 403);
    let by = |id: i32| format!("actor_user_id = {id} AND refusal = 'read_only_view'");
    assert_eq!(site.count(&by(boss.id)).await, 1);
    assert_eq!(site.count(&by(seen.id)).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn player_routes_stay_out_of_the_log_and_strangers_have_no_name() {
    let site = Site::open().await;
    let player = site.player("Curious").await;
    let before = site.count("TRUE").await;
    for rule in ROUTE_AUTHORIZATION.iter().filter(|rule| {
        rule.method == "GET"
            && matches!(
                rule.policy,
                ActorPolicy::Player | ActorPolicy::SelfOrAdminPath { .. }
            )
    }) {
        // Somebody else's account, planet and so on.
        site.status(&site.gateway, &filled(rule.method, rule.path), &player)
            .await;
    }
    let nobody = Account {
        id: 0,
        session: String::new(),
        token: "nonsense".to_string(),
    };
    for (service, route) in [
        (&site.gateway, "GET /api/config/parameters"),
        (&site.bots, "GET /api/admin/bots"),
        (&site.admin, "GET /api/admin/users"),
    ] {
        assert_eq!(site.status(service, route, &nobody).await, 401);
    }
    assert_eq!(site.count("TRUE").await, before);

    // The report of another service names a route it has, and nothing else.
    for route in ["bots: GET /api/planets", "anything the player likes"] {
        let answer = site
            .http
            .post(format!("{}/api/auth/staff-refusals", site.gateway))
            .bearer_auth(&player.token)
            .header("content-type", "application/json")
            .body(serde_json::json!({ "route": route, "path": "/api/planets" }).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status().as_u16(), 400, "{route}");
    }
    assert_eq!(site.count("TRUE").await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_refusals_becomes_a_few_entries_and_a_count() {
    let site = Site::open().await;
    let player = site.player("Flood").await;
    let other = site.player("Other").await;
    // Another number each time is still the same route.
    let routes: Vec<String> = (1..=60)
        .map(|id| format!("GET /api/admin/users/{id}"))
        .collect();
    let answers = futures_util::future::join_all(
        routes
            .iter()
            .map(|route| site.status(&site.admin, route, &player)),
    )
    .await;
    assert!(answers.iter().all(|status| *status == 403), "{answers:?}");
    site.status(&site.admin, &routes[0], &other).await;
    let mine = format!("actor_user_id = {}", player.id);
    assert_eq!(site.count(&mine).await, 5);
    assert_eq!(
        site.count(&format!("actor_user_id = {}", other.id)).await,
        1,
        "the flood of one hides nobody else"
    );
    // Nothing is lost: the rest is counted, and written when the hour is over.
    assert_eq!(site.database.close_staff_refusals(100).await.unwrap(), 0);
    site.run("UPDATE staff_refusal_counts SET started_at = now() - interval '61 minutes'")
        .await;
    assert_eq!(site.database.close_staff_refusals(100).await.unwrap(), 2);
    let summary = site
        .sql
        .query_one(
            "SELECT action, target_id, result, refusal,
                    (after_state->>'repeated')::BIGINT,
                    (after_state->>'untilUnix')::BIGINT >= (after_state->>'fromUnix')::BIGINT
             FROM staff_audit_log WHERE after_state ? 'repeated'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(summary.get::<_, &str>(0), "route.refused");
    assert_eq!(summary.get::<_, &str>(1), "GET /api/admin/users/:id");
    assert_eq!(summary.get::<_, &str>(2), "refused");
    assert_eq!(summary.get::<_, &str>(3), "permission_denied");
    assert_eq!(summary.get::<_, i64>(4), 55);
    assert!(summary.get::<_, bool>(5));
    let left = "SELECT COUNT(*) FROM staff_refusal_counts";
    assert_eq!(
        site.sql
            .query_one(left, &[])
            .await
            .unwrap()
            .get::<_, i64>(0),
        0,
        "nothing about the person stays"
    );

    // The next refusal after the hour also closes it, without the job.
    for route in &routes[..6] {
        site.status(&site.admin, route, &player).await;
    }
    site.run("UPDATE staff_refusal_counts SET started_at = now() - interval '61 minutes'")
        .await;
    site.status(&site.admin, &routes[0], &player).await;
    assert_eq!(site.count("after_state->>'repeated' = '1'").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_that_cannot_be_recorded_is_still_a_refusal() {
    let site = Site::open().await;
    let player = site.player("Curious").await;
    let boss = site.staff("Boss", "superadmin").await;
    site.run("ALTER TABLE staff_audit_log ADD CONSTRAINT broken CHECK (FALSE) NOT VALID")
        .await;
    for (service, route) in [
        (&site.gateway, "GET /api/config/parameters"),
        (&site.gateway, "POST /api/staff-changes"),
        (&site.bots, "GET /api/admin/bots"),
        (&site.bots, "POST /api/admin/bots"),
        (&site.admin, "GET /api/admin/users"),
        (&site.realtime, "GET /api/realtime/events/recent"),
    ] {
        assert_eq!(site.status(service, route, &player).await, 403, "{route}");
    }
    // The person in charge without a recent proof is refused as before, and a
    // change that cannot be put on record does not happen.
    let route = "PUT /api/config/parameters/7";
    assert_eq!(site.status(&site.gateway, route, &boss).await, 503);
    site.run("UPDATE auth_sessions SET authenticated_at = now() - interval '1 hour'")
        .await;
    assert_eq!(site.status(&site.gateway, route, &boss).await, 403);
}

/// Every route that takes a body, with one that ended the process of a service
/// with an older parser. Signed in, because most look at the account first.
#[tokio::test(flavor = "multi_thread")]
async fn hidden_nesting_in_json_is_refused() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let player = site.player("Player").await;
    let nested = platform_testkit::hidden_nesting();
    let body = format!(
        r#"{{"commandId":"nesting-0001","reason":"Nesting","eventType":"page_view","value":{nested},"properties":{nested}}}"#
    );
    let writes = |route: &String| {
        ["POST ", "PUT ", "PATCH "].iter().any(|method| route.starts_with(method))
            // They would end the session that the other routes need.
            && !["session", "logout", "leave"].iter().any(|end| route.contains(end))
    };
    let gateway: Vec<String> = ROUTE_AUTHORIZATION
        .iter()
        .map(|rule| filled(rule.method, rule.path))
        .collect();
    let live = ["POST /api/realtime/publish".to_string()];
    let mut wrong = Vec::new();
    let mut refused_as_json = Vec::new();
    for (service, routes, account) in [
        (&site.admin, admin_routes(), &boss),
        (&site.bots, bot_routes(), &boss),
        (&site.realtime, live.to_vec(), &boss),
        (&site.gateway, gateway, &player),
    ] {
        let mut refused = 0;
        for route in routes.iter().filter(|route| writes(route)) {
            // A route without a body answers and hangs up while it is still being
            // sent, and the client sees only that.
            let Ok(status) = site.answer_to(service, route, account, &body).await else {
                continue;
            };
            refused += usize::from([400, 422].contains(&status.as_u16()));
            // 503: a service that is not here.
            if status.is_server_error() && status.as_u16() != 503 {
                wrong.push(format!("{route}: {status}"));
            }
        }
        refused_as_json.push(refused);
        // The services run in this process, so it would have ended with them.
        site.status(service, &routes[0], account).await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(
        refused_as_json[0] >= 40 && refused_as_json[3] >= 40,
        "too few came as far as the body: {refused_as_json:?}"
    );
}
