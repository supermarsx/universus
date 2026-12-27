//! The other services take an account's role from the live session. This runs
//! each of them against one database.

use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use app_admin_web::{AdminSite, AdminSiteConfig, SiteUrl};
use platform_db::AuthSessionCreateInput;
use platform_testkit::TestDatabase;

fn listen() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    (listener, address)
}

fn serve(router: axum::Router) -> String {
    let (listener, address) = listen();
    let server = axum::Server::from_tcp(listener)
        .unwrap()
        .serve(router.into_make_service());
    tokio::spawn(async move { server.await.unwrap() });
    format!("http://{address}")
}

struct Account {
    id: i32,
    token: String,
}

/// A signed-in account. With a role, the admin site is open for its session.
async fn sign_in(db: &TestDatabase, name: &str, role: Option<&str>) -> Account {
    let id: i32 = db
        .client()
        .await
        .query_one(
            // The flag, as an old tool or a hand-written statement would set it.
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES ($1::TEXT, $1::TEXT || '@example.test', '!test!', 1, TRUE) RETURNING id",
            &[&name],
        )
        .await
        .unwrap()
        .get(0);
    if let Some(role) = role {
        db.grant_staff_role(id, role).await;
    }
    let session = platform_auth::generate_secure_id();
    let issue = db
        .database()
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
    if role.is_some() {
        db.open_staff_session(&session).await;
    }
    let token = platform_auth::generate_session_token_with_email(
        &platform_auth::AuthConfig::from_env(),
        &issue.principal.user_id,
        &issue.principal.username,
        None,
        "superadmin",
        Some(issue.principal.universe_id),
        &session,
        issue.principal.auth_epoch,
    )
    .unwrap();
    Account { id, token }
}

/// The admin site on a port of its own. Returns the address of a page.
async fn serve_admin_site(db: &TestDatabase, gateway: &str) -> String {
    let database = db.database();
    database.ensure_admin_site_address().await.unwrap();
    let slug = database.host_admin_site_address().await.unwrap();
    let admin_api = serve(app_admin_api::build_router(
        app_admin_api::state::AppState::new(database),
    ));
    let (listener, address) = listen();
    let site = AdminSite::new(AdminSiteConfig {
        shared_port: false,
        site_url: SiteUrl::parse("ADMIN_SITE_URL", &format!("http://{address}")).unwrap(),
        game_url: None,
        admin_api_url: admin_api,
        gateway_url: gateway.to_string(),
        auth: platform_auth::AuthConfig::from_env(),
        proxies: Default::default(),
    });
    while !site.ready().await {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let server = axum::Server::from_tcp(listener)
        .unwrap()
        .serve(app_admin_web::own_port_router(site).into_make_service());
    tokio::spawn(async move { server.await.unwrap() });
    format!("http://{address}/{slug}/security")
}

/// One admin route of each service.
struct Services {
    admin: Vec<(&'static str, reqwest::Method, String)>,
    gateway: String,
    realtime: SocketAddr,
    /// A page of the admin site that every staff member may open.
    staff_page: String,
}

impl Services {
    async fn start(db: &TestDatabase) -> Self {
        let (free_port, realtime) = listen();
        drop(free_port);
        std::env::set_var("UNIVERSUS_ENV", "development");
        std::env::set_var("DATABASE_URL", db.connection_url());
        std::env::set_var("PORT", realtime.port().to_string());
        let database = db.database();
        let gateway = serve(app_api_gateway::routes::build_router_with_dependencies(
            "app-api-gateway",
            Some(database.clone()),
            app_api_gateway::accounts::AccountRepository::from_environment(Some(database)),
        ));
        std::env::set_var("API_GATEWAY_URL", &gateway);
        let bots = serve(app_bot_api::build_router());
        let staff_page = serve_admin_site(db, &gateway).await;
        let running = tokio::spawn(app_realtime_gateway::serve());
        while tokio::net::TcpStream::connect(realtime).await.is_err() {
            assert!(!running.is_finished(), "realtime did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        use reqwest::Method;
        let admin = vec![
            (
                "gateway",
                Method::GET,
                format!("{gateway}/api/config/parameters"),
            ),
            ("bot API", Method::GET, format!("{bots}/api/admin/bots")),
            (
                "realtime",
                Method::GET,
                format!("http://{realtime}/api/realtime/events/recent"),
            ),
        ];
        Self {
            admin,
            gateway,
            realtime,
            staff_page,
        }
    }

    /// Whether the admin site lets the account in, with the token in its cookie.
    async fn is_staff(&self, account: &Account) -> bool {
        let status = reqwest::Client::new()
            .get(&self.staff_page)
            .header("cookie", format!("universus_staff={}", account.token))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16();
        assert!([200, 401, 403].contains(&status), "admin web: {status}");
        status == 200
    }

    /// Whether each service lets the account past its role check.
    async fn admit(&self, account: &Account) -> Vec<(&'static str, bool)> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let mut answers = Vec::new();
        for (service, method, url) in &self.admin {
            let status = client
                .request(method.clone(), url)
                .bearer_auth(&account.token)
                .send()
                .await
                .unwrap_or_else(|error| panic!("{service}: {error}"))
                .status()
                .as_u16();
            assert!(
                [200, 401, 403].contains(&status),
                "{service} answered {status}"
            );
            answers.push((*service, ![401, 403].contains(&status)));
        }
        answers
    }

    /// What a service answers to a player: the gateway, the live connection, and
    /// its list of channels.
    async fn answers(&self, token: &str) -> [u16; 3] {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let (gateway, realtime) = (&self.gateway, self.realtime);
        let requests = [
            client.get(format!("{gateway}/api/planets")),
            client
                .get(format!("http://{realtime}/ws"))
                .header("connection", "Upgrade")
                .header("upgrade", "websocket")
                .header("sec-websocket-version", "13")
                .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
            client.get(format!("http://{realtime}/api/realtime/channels")),
        ];
        let mut answers = [0; 3];
        for (answer, request) in answers.iter_mut().zip(requests) {
            let sent = request.bearer_auth(token).send().await.unwrap();
            *answer = sent.status().as_u16();
        }
        answers
    }

    fn all(&self, admitted: bool) -> Vec<(&'static str, bool)> {
        self.admin
            .iter()
            .map(|(service, _, _)| (*service, admitted))
            .collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_service_takes_the_old_flag_and_every_service_sees_a_removed_role() {
    let db = TestDatabase::create().await;
    let services = Services::start(&db).await;
    let owner = sign_in(&db, "Owner", Some("superadmin")).await;
    let second = sign_in(&db, "Second", Some("superadmin")).await;
    let flagged = sign_in(&db, "Flagged", None).await;
    let moderator = sign_in(&db, "Moderator", Some("mod")).await;

    assert_eq!(services.admit(&owner).await, services.all(true));
    assert_eq!(services.admit(&second).await, services.all(true));
    assert_eq!(services.admit(&flagged).await, services.all(false));
    // These services know admins only, so lower staff are players there.
    assert_eq!(services.admit(&moderator).await, services.all(false));
    for (account, staff) in [
        (&owner, true),
        (&second, true),
        (&flagged, false),
        (&moderator, true),
    ] {
        assert_eq!(services.is_staff(account).await, staff, "{}", account.id);
    }

    // A view of a player's account opens the game at the gateway, and nothing
    // anywhere else (ACT-011).
    assert_eq!(services.answers(&flagged.token).await, [200, 101, 200]);
    let api = serve(app_admin_api::build_router(
        app_admin_api::state::AppState::new(db.database()),
    ));
    let client = reqwest::Client::new();
    let started = client
        .post(format!("{api}/api/admin/users/{}/view", flagged.id))
        .bearer_auth(&owner.token)
        .header("content-type", "application/json")
        .body(r#"{"commandId": "view-for-services", "reason": "A complaint"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(started.status().as_u16(), 200);
    let started: serde_json::Value =
        serde_json::from_slice(&started.bytes().await.unwrap()).unwrap();
    let opened = client
        .post(format!("{}/api/auth/staff-view/open", services.gateway))
        .header("content-type", "application/json")
        .body(serde_json::json!({"code": started["data"]["code"], "universeId": 1}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(opened.status().as_u16(), 200);
    let opened: serde_json::Value = serde_json::from_slice(&opened.bytes().await.unwrap()).unwrap();
    let view = Account {
        id: flagged.id,
        token: opened["data"]["accessToken"].as_str().unwrap().to_string(),
    };
    assert_eq!(services.answers(&view.token).await, [200, 401, 401]);
    assert_eq!(services.admit(&view).await, services.all(false));
    assert!(!services.is_staff(&view).await);

    // A change at the bot API is recorded before it begins, and needs a proof of
    // the last minutes (ADM-009, ADM-014).
    let sql = db.client().await;
    let bots = &services.admin.iter().find(|(name, ..)| *name == "bot API");
    let bots = &bots.unwrap().2;
    // How it ended is an entry of its own, which the bot API has reported.
    for (age, result, action, refusal) in [
        ("0 minutes", "done", "route.change", None),
        (
            "6 minutes",
            "refused",
            "route.refused",
            Some("step_up_required"),
        ),
    ] {
        sql.batch_execute(&format!(
            "UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '{age}'"
        ))
        .await
        .unwrap();
        let answer = client
            .post(bots)
            .bearer_auth(&owner.token)
            .header("content-type", "application/json")
            .body("{}")
            .send()
            .await
            .unwrap();
        let status = answer.status().as_u16();
        let body = answer.text().await.unwrap();
        assert_eq!(status == 403, result == "refused", "{status} {body}");
        assert_eq!(body.contains("step_up_required"), result == "refused");
        let entry = sql
            .query_one(
                "SELECT result, actor_user_id, action, refusal, request_id IS NOT NULL
                 FROM staff_audit_log ORDER BY id DESC LIMIT 1",
                &[],
            )
            .await
            .unwrap();
        assert_eq!(entry.get::<_, &str>(0), result);
        assert_eq!(entry.get::<_, Option<i32>>(1), Some(owner.id));
        assert_eq!(entry.get::<_, &str>(2), action);
        assert_eq!(entry.get::<_, Option<&str>>(3), refusal);
        assert_eq!(entry.get::<_, bool>(4), result == "done");
    }
    sql.batch_execute("UPDATE auth_sessions SET authenticated_at = now()")
        .await
        .unwrap();

    // A password alone gives no power, also not to a superadmin (ADM-007).
    db.client()
        .await
        .execute(
            "DELETE FROM staff_sessions WHERE user_id = $1",
            &[&owner.id],
        )
        .await
        .unwrap();
    assert_eq!(services.admit(&owner).await, services.all(false));
    assert!(!services.is_staff(&owner).await);

    db.client()
        .await
        .execute(
            "DELETE FROM staff_role_grants WHERE user_id = $1",
            &[&second.id],
        )
        .await
        .unwrap();
    assert_eq!(services.admit(&second).await, services.all(false));
    assert!(!services.is_staff(&second).await);
}
