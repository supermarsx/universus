//! The other services take an account's role from the live session. This runs
//! each of them against one database.

use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use app_admin_web::{AdminConfig, AdminMode};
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

/// One admin route of each service.
struct Services(Vec<(&'static str, reqwest::Method, String)>);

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
        let mode = AdminMode::OwnPort(Box::new(platform_auth::AuthConfig::from_env()));
        let pages = serve(app_admin_web::router(
            AdminConfig::new("/admin", mode).unwrap(),
        ));
        let page = app_admin_web::nav_links("/admin").next().unwrap().0;
        let running = tokio::spawn(app_realtime_gateway::serve());
        while tokio::net::TcpStream::connect(realtime).await.is_err() {
            assert!(!running.is_finished(), "realtime did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        use reqwest::Method;
        Self(vec![
            (
                "gateway",
                Method::GET,
                format!("{gateway}/api/config/parameters"),
            ),
            ("bot API", Method::GET, format!("{bots}/api/admin/bots")),
            (
                "realtime",
                Method::POST,
                format!("http://{realtime}/chat/messages/1/pin"),
            ),
            ("admin web", Method::GET, format!("{pages}{page}")),
        ])
    }

    /// Whether each service lets the account past its role check.
    async fn admit(&self, account: &Account) -> Vec<(&'static str, bool)> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let mut answers = Vec::new();
        for (service, method, url) in &self.0 {
            let status = client
                .request(method.clone(), url)
                .bearer_auth(&account.token)
                .send()
                .await
                .unwrap_or_else(|error| panic!("{service}: {error}"))
                .status()
                .as_u16();
            assert!(
                [200, 401, 403, 501].contains(&status),
                "{service} answered {status}"
            );
            answers.push((*service, ![401, 403].contains(&status)));
        }
        answers
    }

    fn all(&self, admitted: bool) -> Vec<(&'static str, bool)> {
        self.0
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

    db.client()
        .await
        .execute(
            "DELETE FROM staff_role_grants WHERE user_id = $1",
            &[&second.id],
        )
        .await
        .unwrap();
    assert_eq!(services.admit(&second).await, services.all(false));
}
