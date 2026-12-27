//! Identity journeys on PostgreSQL: client address, recovery, second factor,
//! step-up and restricted sessions.

use std::net::SocketAddr;
use std::sync::OnceLock;

use app_api_gateway::accounts::{AccountRepository, IdentityKeys};
use app_api_gateway::auth_guard::with_client_address;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use platform_auth::{TrustedProxies, ACCESS_TOKEN_HEADER, REFRESH_TOKEN_HEADER};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio::sync::{Mutex, MutexGuard};
use tower::ServiceExt;

const PASSWORD: &str = "CorrectHorse1";
const NEW_PASSWORD: &str = "AnotherHorse2";
const PROXY: [u8; 4] = [10, 9, 0, 2];
const GAME_ROUTE: &str = "/api/account/resources";

struct Site {
    app: Router,
    shared_staff: bool,
    db: TestDatabase,
    sql: tokio_postgres::Client,
    /// Password hashing admits few callers at once, so journeys take turns.
    _turn: MutexGuard<'static, ()>,
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Answer {
    fn header(&self, name: &str) -> String {
        self.headers[name].to_str().unwrap().to_string()
    }

    fn access(&self) -> String {
        assert_eq!(self.status, StatusCode::OK, "{}", self.body);
        self.header(ACCESS_TOKEN_HEADER)
    }

    fn refresh(&self) -> String {
        self.header(REFRESH_TOKEN_HEADER)
    }

    fn code(&self) -> &str {
        self.body["code"].as_str().unwrap_or_default()
    }
}

impl Site {
    async fn open() -> Self {
        static TURN: OnceLock<Mutex<()>> = OnceLock::new();
        let turn = TURN.get_or_init(Mutex::default).lock().await;
        for (name, value) in [
            ("UNIVERSUS_ENV", "test"),
            ("PUBLIC_SITE_URL", "https://play.example.test"),
            ("ADMIN_SITE_SHARED_PORT", "false"),
            ("JWT_SECRET", "integration-only-jwt-secret"),
            ("AUTH_ALLOW_LEGACY_HS256", "true"),
        ] {
            std::env::set_var(name, value);
        }
        let db = TestDatabase::create().await;
        let sql = db.client().await;
        let database = db.database();
        let app = with_client_address(
            build_router_with_dependencies(
                "identity-test",
                Some(database.clone()),
                AccountRepository::from_environment(Some(database)),
            ),
            TrustedProxies::parse("10.9.0.2").unwrap(),
        );
        Self {
            app,
            shared_staff: false,
            db,
            sql,
            _turn: turn,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        from: ([u8; 4], &str),
        body: Value,
    ) -> Answer {
        let ((status, headers), body) = platform_testkit::solving_challenges(body, |body| {
            self.send_once(method, path, token, from, body)
        })
        .await;
        Answer {
            status,
            headers,
            body,
        }
    }

    async fn send_once(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        from: ([u8; 4], &str),
        body: Value,
    ) -> ((StatusCode, HeaderMap), Value) {
        self.send_bound(method, path, token, from, body, None).await
    }

    async fn staff_login(&self, binding: &str, body: Value) -> Answer {
        let ((status, headers), body) = platform_testkit::solving_challenges(body, |body| {
            self.send_bound(
                "POST",
                "/api/auth/login",
                None,
                (PROXY, "198.51.100.1"),
                body,
                Some(binding),
            )
        })
        .await;
        Answer {
            status,
            headers,
            body,
        }
    }

    async fn send_bound(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        (peer, forwarded): ([u8; 4], &str),
        body: Value,
        binding: Option<&str>,
    ) -> ((StatusCode, HeaderMap), Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", forwarded);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(binding) = binding {
            request = request
                .header(platform_auth::STAFF_SITE_HEADER, "1")
                .header("x-staff-login-binding", binding);
        }
        if self.shared_staff
            && (binding.is_some()
                || path.starts_with("/api/auth/passkeys")
                || path == "/api/auth/step-up")
        {
            request = request
                .header(platform_auth::SHARED_STAFF_HEADER, "1")
                .header(header::HOST, "gateway.internal.test")
                .header(header::ORIGIN, "https://wrong.example.test");
        }
        let mut request = request.body(Body::from(body.to_string())).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from((peer, 40_000))));
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for name in [ACCESS_TOKEN_HEADER, REFRESH_TOKEN_HEADER] {
            if let Some(token) = headers.get(name) {
                assert!(!text.contains(token.to_str().unwrap()), "{path}: {text}");
            }
        }
        let body = serde_json::from_slice(&bytes).unwrap_or_default();
        ((status, headers), body)
    }

    async fn post(&self, path: &str, token: Option<&str>, body: Value) -> Answer {
        self.send("POST", path, token, (PROXY, "198.51.100.1"), body)
            .await
    }

    async fn get(&self, path: &str, token: &str) -> Answer {
        self.send(
            "GET",
            path,
            Some(token),
            (PROXY, "198.51.100.1"),
            json!(null),
        )
        .await
    }

    async fn login(&self, email: &str, password: &str, code: Option<&str>) -> Answer {
        self.post(
            "/api/auth/login",
            None,
            json!({"email": email, "password": password, "code": code}),
        )
        .await
    }

    async fn register(&self, name: &str) -> Answer {
        let answer = self
            .post(
                "/api/auth/register",
                None,
                platform_testkit::sign_up_body(name, &format!("{name}@example.test"), PASSWORD),
            )
            .await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        answer
    }

    /// The token the email worker will write into the newest message.
    async fn mailed_token(&self, purpose: &str) -> String {
        let event_id: String = self
            .sql
            .query_one(
                "SELECT event_id FROM auth_action_tokens WHERE purpose = $1
                 ORDER BY created_at DESC LIMIT 1",
                &[&purpose],
            )
            .await
            .unwrap()
            .get(0);
        IdentityKeys::from_environment()
            .unwrap()
            .action_tokens
            .token(purpose, &event_id)
            .to_string()
    }

    async fn count(&self, query: &str) -> i64 {
        self.sql.query_one(query, &[]).await.unwrap().get(0)
    }

    async fn is_live(&self, token: &str) -> bool {
        match self.get("/api/auth/session", token).await.status {
            StatusCode::OK => true,
            StatusCode::UNAUTHORIZED => false,
            status => panic!("unexpected status {status}"),
        }
    }
}

fn totp(secret_text: &str, step_offset: i64) -> String {
    let mut bits = String::new();
    for character in secret_text.chars() {
        let value = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".find(character).unwrap();
        bits.push_str(&format!("{value:05b}"));
    }
    let secret: Vec<u8> = (0..bits.len() / 8)
        .map(|index| u8::from_str_radix(&bits[index * 8..index * 8 + 8], 2).unwrap())
        .collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    platform_auth::totp_code(&secret, now / 30 + step_offset)
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_of_one_client_do_not_block_another_behind_the_proxy() {
    let site = Site::open().await;
    site.register("Bobby").await;
    let site = &site;
    let attempt = |peer: [u8; 4], forwarded: String, email: String, password: &'static str| async move {
        site.send(
            "POST",
            "/api/auth/login",
            None,
            (peer, &forwarded),
            json!({"email": email, "password": password}),
        )
        .await
    };
    // The client also forges an entry; the proxy appended the real one.
    for index in 0..25 {
        let forged = format!("203.0.113.{index}, 198.51.100.7");
        let answer = attempt(
            PROXY,
            forged,
            format!("ghost{index}@example.test"),
            "WrongPassword1",
        )
        .await;
        let expected = if index < 20 {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::TOO_MANY_REQUESTS
        };
        assert_eq!(answer.status, expected, "attempt {index}");
    }
    let other = attempt(
        PROXY,
        "198.51.100.8".into(),
        "bobby@example.test".into(),
        PASSWORD,
    )
    .await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.body);

    // Somebody who reaches the gateway directly cannot choose an address.
    let direct = [192, 0, 2, 66];
    for index in 0..21 {
        let forged = format!("203.0.113.{index}");
        let answer = attempt(
            direct,
            forged,
            format!("spook{index}@example.test"),
            "WrongPassword1",
        )
        .await;
        assert_eq!(
            answer.status == StatusCode::TOO_MANY_REQUESTS,
            index >= 20,
            "attempt {index}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_cannot_end_the_session_of_another() {
    let site = Site::open().await;
    let alice = site.register("Alice").await;
    let bob = site.register("Bobby").await;
    let path = format!(
        "/api/auth/sessions/{}",
        alice.body["data"]["sessionId"].as_str().unwrap()
    );
    let from = (PROXY, "198.51.100.1");
    let answer = site
        .send("DELETE", &path, Some(&bob.access()), from, json!(null))
        .await;
    assert_eq!(answer.body["data"]["revoked"], false);
    let refreshed = site
        .post(
            "/api/auth/refresh",
            None,
            json!({"refreshToken": alice.refresh()}),
        )
        .await;
    assert!(site.is_live(&refreshed.access()).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn password_reset_works_once_and_reveals_nothing() {
    let site = Site::open().await;
    let session = site.register("Alice").await.access();
    let forgot =
        |email: &'static str| site.post("/api/auth/password/forgot", None, json!({"email": email}));

    let started = std::time::Instant::now();
    let unknown = forgot("nobody@example.test").await;
    assert!(started.elapsed() >= std::time::Duration::from_millis(400));
    assert_eq!(
        site.count("SELECT COUNT(*) FROM auth_action_tokens WHERE purpose = 'password_reset'")
            .await,
        0
    );
    let known = forgot("ALICE@example.test").await;
    assert_eq!(known.status, StatusCode::ACCEPTED);
    assert_eq!((known.status, &known.body), (unknown.status, &unknown.body));
    let first = site.mailed_token("password_reset").await;
    forgot("alice@example.test").await;
    let second = site.mailed_token("password_reset").await;
    assert_eq!(
        site.count(
            "SELECT COUNT(*) FROM communication_outbox AS mail
             JOIN auth_action_tokens AS token
               ON mail.payload_identity = 'security_event:' || token.event_id
             WHERE mail.template_key = 'password_reset' AND mail.state = 'pending'"
        )
        .await,
        2
    );

    let reset = |token: String, password: &'static str| {
        site.post(
            "/api/auth/password/reset",
            None,
            json!({"token": token, "password": password}),
        )
    };
    for invalid in [first, "x".repeat(43)] {
        let answer = reset(invalid, NEW_PASSWORD).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert_eq!(answer.code(), "link_invalid");
    }
    assert!(site.is_live(&session).await);
    // A weak password does not use up the link.
    assert_eq!(
        reset(second.clone(), "weak").await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        reset(second.clone(), NEW_PASSWORD).await.status,
        StatusCode::OK
    );
    assert!(!site.is_live(&session).await);
    assert_eq!(reset(second, NEW_PASSWORD).await.code(), "link_invalid");
    let login = |password| site.login("alice@example.test", password, None);
    assert_eq!(login(PASSWORD).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(login(NEW_PASSWORD).await.status, StatusCode::OK);

    forgot("alice@example.test").await;
    let expired = site.mailed_token("password_reset").await;
    site.sql
        .batch_execute(
            "UPDATE auth_action_tokens
             SET created_at = now() - interval '2 hours', expires_at = now() - interval '1 second'
             WHERE purpose = 'password_reset' AND consumed_at IS NULL",
        )
        .await
        .unwrap();
    assert_eq!(reset(expired, PASSWORD).await.code(), "link_invalid");

    // The limit per address is the same for known and unknown ones.
    let mut statuses = Vec::new();
    for email in ["alice@example.test", "nobody@example.test"] {
        let mut last = StatusCode::ACCEPTED;
        for index in 0..4 {
            last = site
                .send(
                    "POST",
                    "/api/auth/password/forgot",
                    None,
                    (PROXY, &format!("198.51.100.{}", 20 + index)),
                    json!({"email": email}),
                )
                .await
                .status;
        }
        statuses.push(last);
    }
    assert_eq!(statuses, [StatusCode::TOO_MANY_REQUESTS; 2]);
}

#[tokio::test(flavor = "multi_thread")]
async fn password_change_ends_the_other_sessions_only() {
    let site = Site::open().await;
    let registered = site.register("Alice").await;
    let (current, old_refresh) = (registered.access(), registered.refresh());
    let other = site
        .login("alice@example.test", PASSWORD, None)
        .await
        .access();
    let token = current.clone();
    let wrong = site
        .post(
            "/api/auth/password/change",
            Some(&token),
            json!({"currentPassword": "WrongPassword1", "newPassword": NEW_PASSWORD}),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);
    assert_eq!(wrong.code(), "password_incorrect");
    assert!(site.is_live(&other).await);

    let changed = site
        .post(
            "/api/auth/password/change",
            Some(&token),
            json!({"currentPassword": PASSWORD, "newPassword": NEW_PASSWORD}),
        )
        .await;
    let replacement = changed.access();
    assert!(site.is_live(&replacement).await);
    assert!(!site.is_live(&other).await);
    assert!(!site.is_live(&current).await);
    // The list of devices does not show what the change has ended.
    let list = site.get("/api/auth/sessions", &replacement).await;
    let sessions = list.body["data"].as_array().unwrap();
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(sessions[0]["current"], true);
    let refresh =
        |token: String| site.post("/api/auth/refresh", None, json!({"refreshToken": token}));
    assert_eq!(refresh(old_refresh).await.status, StatusCode::UNAUTHORIZED);
    assert!(
        site.is_live(&refresh(changed.refresh()).await.access())
            .await
    );
    assert_eq!(
        site.count(
            "SELECT COUNT(*) FROM communication_outbox WHERE template_key = 'password_changed'"
        )
        .await,
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_language_of_the_page_is_that_of_the_first_mail() {
    let site = Site::open().await;
    let sign_up = |name: &'static str, language: Value| {
        let mut body =
            platform_testkit::sign_up_body(name, &format!("{name}@example.test"), PASSWORD);
        body["language"] = language;
        site.post("/api/auth/register", None, body)
    };
    let alice = sign_up("Alice", json!("pt-PT")).await;
    assert_eq!(alice.status, StatusCode::OK, "{}", alice.body);
    // A language without mails is no reason to turn anybody away.
    let bobby = sign_up("Bobby", json!("xx")).await;
    assert_eq!(bobby.status, StatusCode::OK, "{}", bobby.body);

    let site = &site;
    let saved = |token: String| async move {
        let answer = site.get("/api/account/language", &token).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        answer.body["data"]["language"].clone()
    };
    assert_eq!(saved(alice.access()).await, "pt-PT");
    assert_eq!(saved(bobby.access()).await, Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn addresses_are_verified_changed_and_restored_by_link() {
    let site = Site::open().await;
    let registered = site.register("Alice").await;
    assert_eq!(registered.body["data"]["verificationQueued"], true);
    site.register("Bobby").await;
    let token: String = {
        let row = site
            .sql
            .query_one(
                "SELECT event_id FROM auth_action_tokens AS token
                 JOIN users ON users.id = token.user_id WHERE users.username = 'Alice'",
                &[],
            )
            .await
            .unwrap();
        IdentityKeys::from_environment()
            .unwrap()
            .action_tokens
            .token("email_verification", row.get(0))
            .to_string()
    };
    let link = |action: &'static str, token: String| {
        site.post(
            match action {
                "verify" => "/api/auth/email/verify",
                "confirm" => "/api/auth/email/confirm",
                _ => "/api/auth/email/undo",
            },
            None,
            json!({"token": token}),
        )
    };
    // A link is good for its own purpose only.
    assert_eq!(link("confirm", token.clone()).await.code(), "link_invalid");
    assert_eq!(link("verify", token.clone()).await.status, StatusCode::OK);
    assert_eq!(link("verify", token).await.code(), "link_invalid");
    let verified = "SELECT COUNT(*) FROM users
        JOIN communication_verified_contacts AS contact
          ON contact.user_id = users.id AND contact.revoked_at IS NULL
        WHERE users.username = 'Alice' AND users.email_verified";
    assert_eq!(site.count(verified).await, 1);

    let session = registered.access();
    let change = |email: &'static str| {
        site.post(
            "/api/auth/email/change",
            Some(&session),
            json!({"email": email, "password": PASSWORD}),
        )
    };
    let taken = change("bobby@example.test").await;
    let pending = "SELECT COUNT(*) FROM auth_action_tokens WHERE purpose = 'email_change'";
    assert_eq!(site.count(pending).await, 0);
    let free = change("alice.new@example.test").await;
    assert_eq!((free.status, &free.body), (taken.status, &taken.body));
    assert_eq!(site.count(pending).await, 1);
    assert!(site.is_live(&session).await);

    let confirm = site.mailed_token("email_change").await;
    assert_eq!(link("confirm", confirm).await.status, StatusCode::OK);
    assert!(!site.is_live(&session).await);
    assert_eq!(site.count(verified).await, 1);
    let login = |email: &'static str| site.login(email, PASSWORD, None);
    assert_eq!(
        login("alice@example.test").await.status,
        StatusCode::UNAUTHORIZED
    );
    let changed = login("alice.new@example.test").await.access();

    // The old address stays reserved while the change can be undone.
    let squatter = site
        .post(
            "/api/auth/register",
            None,
            platform_testkit::sign_up_body("Squatter", "alice@example.test", PASSWORD),
        )
        .await;
    assert_eq!(squatter.status, StatusCode::CONFLICT);
    let undo_target = site
        .count(
            "SELECT COUNT(*) FROM auth_action_tokens AS token
             JOIN communication_outbox AS mail
               ON mail.payload_identity = 'security_event:' || token.event_id
             WHERE token.purpose = 'email_change_undo'
               AND LOWER(token.target_email) = 'alice@example.test'
               AND token.expires_at > now() + interval '6 days'",
        )
        .await;
    assert_eq!(undo_target, 1);
    let undo = site.mailed_token("email_change_undo").await;
    assert_eq!(link("undo", undo.clone()).await.status, StatusCode::OK);
    assert_eq!(link("undo", undo).await.code(), "link_invalid");
    assert!(!site.is_live(&changed).await);
    assert_eq!(login("alice@example.test").await.status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_link_requires_an_approved_factor_and_a_bound_admin_passkey() {
    staff_passkey_journey(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_staff_passkeys_use_only_the_configured_public_origin() {
    staff_passkey_journey(true).await;
}

async fn staff_passkey_journey(shared: bool) {
    use webauthn_authenticator_rs::{
        prelude::{Url, WebauthnAuthenticator},
        softpasskey::SoftPasskey,
    };
    let mut site = Site::open().await;
    std::env::set_var("ADMIN_SITE_URL", "http://localhost:4305");
    // Both admin entry points remain available when the shared site is enabled.
    std::env::set_var("ADMIN_SITE_SHARED_PORT", "true");
    site.shared_staff = shared;
    let session = site.register("Alice").await.access();
    let email = "alice@example.test";
    let user: i32 = site
        .sql
        .query_one("SELECT id FROM users WHERE email=$1", &[&email])
        .await
        .unwrap()
        .get(0);
    platform_testkit::verify_address(&site.sql, user).await;
    let start = site
        .post(
            "/api/auth/second-factor/enrolment",
            Some(&session),
            json!({"password":PASSWORD}),
        )
        .await;
    let secret = start.body["data"]["secret"].as_str().unwrap();
    let confirm = site
        .post(
            "/api/auth/second-factor/confirmation",
            Some(&session),
            json!({"code":totp(secret,0)}),
        )
        .await;
    let codes = &confirm.body["data"]["recoveryCodes"];
    site.db.grant_staff_role(user, "superadmin").await;
    let binding = platform_auth::generate_secure_id();
    let other = platform_auth::generate_secure_id();
    let send = json!({"email":email,"password":"","staffLink":"send"});
    assert_eq!(
        site.staff_login(&binding, send.clone()).await.code(),
        "email_login_sent"
    );
    assert_eq!(
        site.count("SELECT COUNT(*) FROM auth_action_tokens WHERE staff_binding IS NOT NULL")
            .await,
        0
    );
    let signed = site
        .staff_login(
            &binding,
            json!({"email":email,"password":PASSWORD,"code":codes[0]}),
        )
        .await
        .access();
    let options = "/api/auth/passkeys/register/options";
    assert!(!site
        .post(options, Some(&signed), json!({}))
        .await
        .status
        .is_success());
    site.sql.batch_execute(
        "INSERT INTO staff_factor_approvals(user_id, factor_confirmed_at)
         SELECT user_id,confirmed_at FROM auth_second_factors;
         INSERT INTO staff_sessions(session_id,user_id) SELECT session_id,user_id FROM auth_sessions WHERE staff_site;"
    ).await.unwrap();
    let ceremony = site.post(options, Some(&signed), json!({})).await;
    let registration = &ceremony.body["data"];
    assert_eq!(
        registration["publicKey"]["rp"]["id"],
        if shared {
            "play.example.test"
        } else {
            "localhost"
        },
        "{}",
        ceremony.body
    );
    let mut device = SoftPasskey::new(true);
    let origin = Url::parse(if shared {
        "https://play.example.test"
    } else {
        "http://localhost:4305"
    })
    .unwrap();
    let credential = device
        .do_registration(
            origin.clone(),
            serde_json::from_value(registration.clone()).unwrap(),
        )
        .unwrap();
    let finish = site.post("/api/auth/passkeys/register/finish",Some(&signed),
        json!({"challengeId":registration["challengeId"],"name":"Admin","credential":credential})).await;
    assert_eq!(finish.status, StatusCode::OK, "{}", finish.body);
    let list = "/api/auth/passkeys";
    let keys = site.get(list, &signed).await;
    let registered = &keys.body["data"]["keys"][0];
    assert_eq!(registered["name"], "Admin", "{}", keys.body);
    site.shared_staff = !shared;
    assert_eq!(
        site.get(list, &signed).await.body["data"]["keys"],
        json!([])
    );
    assert_eq!(
        site.post(
            "/api/auth/passkeys/remove",
            Some(&signed),
            json!({"id":registered["id"]})
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    site.shared_staff = shared;
    assert!(site.login(email, PASSWORD, None).await.body["data"]["passkey"].is_null());
    assert_eq!(
        site.staff_login(&binding, send).await.code(),
        "email_login_sent"
    );
    let link = site.mailed_token("email_login").await;
    let mut request = json!({"email":email,"password":"","staffLink":link});
    assert_eq!(
        site.staff_login(&other, request.clone()).await.status,
        StatusCode::UNAUTHORIZED
    );
    let challenge = site.staff_login(&binding, request.clone()).await;
    assert_eq!(
        challenge.code(),
        "second_factor_required",
        "{}",
        challenge.body
    );
    let mut sign = |challenge: &Answer| {
        let options = &challenge.body["data"]["passkey"];
        let assertion = device
            .do_authentication(
                origin.clone(),
                serde_json::from_value(options.clone()).unwrap(),
            )
            .unwrap();
        format!(
            "webauthn:{}",
            json!({"challengeId":options["challengeId"],"credential":assertion})
        )
    };
    request["code"] = codes[1].clone();
    assert_eq!(
        site.staff_login(&binding, request.clone()).await.code(),
        "second_factor_invalid"
    );
    request["code"] = json!(sign(&challenge));
    let success = site.staff_login(&binding, request.clone()).await;
    assert_eq!(success.status, StatusCode::OK, "{}", success.body);
    assert_eq!(
        site.staff_login(&binding, request).await.status,
        StatusCode::UNAUTHORIZED
    );
    let step = "/api/auth/step-up";
    let wrong = site
        .post(step, Some(&signed), json!({"password":PASSWORD}))
        .await;
    let wrong_proof = sign(&wrong);
    site.shared_staff = !shared;
    assert_eq!(
        site.post(
            step,
            Some(&signed),
            json!({"password":PASSWORD,"code":wrong_proof})
        )
        .await
        .code(),
        "second_factor_invalid"
    );
    site.shared_staff = shared;
    let challenge = site
        .post(step, Some(&signed), json!({"password":PASSWORD}))
        .await;
    let response = json!({"password":PASSWORD,"code":sign(&challenge)});
    assert_eq!(
        site.post(step, Some(&success.access()), response.clone())
            .await
            .code(),
        "second_factor_invalid"
    );
    assert_eq!(
        site.post(step, Some(&signed), response).await.code(),
        "second_factor_invalid"
    );
    let fresh = site
        .post(step, Some(&signed), json!({"password":PASSWORD}))
        .await;
    assert_eq!(
        site.post(
            step,
            Some(&signed),
            json!({"password":PASSWORD,"code":sign(&fresh)})
        )
        .await
        .status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn shared_staff_marker_requires_a_trusted_peer_and_explicit_configuration() {
    let mut site = Site::open().await;
    let token = site.register("Pilot").await.access();
    site.shared_staff = true;
    let list = "/api/auth/passkeys";
    // A forged forwarded address does not change the actual connection peer.
    for (enabled, peer, status) in [
        ("false", PROXY, StatusCode::UNAUTHORIZED),
        ("true", [198, 51, 100, 2], StatusCode::UNAUTHORIZED),
        ("true", PROXY, StatusCode::OK),
    ] {
        std::env::set_var("ADMIN_SITE_SHARED_PORT", enabled);
        let response = site
            .send("GET", list, Some(&token), (peer, "10.9.0.2"), json!(null))
            .await;
        assert_eq!(response.status, status, "{}", response.body);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn passkey_supplements_totp_and_never_replaces_primary_authentication() {
    use webauthn_authenticator_rs::{
        prelude::{Url, WebauthnAuthenticator},
        softpasskey::SoftPasskey,
    };

    let site = Site::open().await;
    let session = site.register("Alice").await.access();
    let options = "/api/auth/passkeys/register/options";
    let finish = "/api/auth/passkeys/register/finish";
    let list = "/api/auth/passkeys";
    let email = "alice@example.test";
    let origin = Url::parse("https://play.example.test").unwrap();
    let mut device = SoftPasskey::new(true);
    assert!(!site
        .post(options, None, json!({}))
        .await
        .status
        .is_success());
    assert!(!site
        .post(options, Some(&session), json!({}))
        .await
        .status
        .is_success());
    let enrollment = site
        .post(
            "/api/auth/second-factor/enrolment",
            Some(&session),
            json!({"password":PASSWORD}),
        )
        .await;
    let secret = enrollment.body["data"]["secret"].as_str().unwrap();
    let confirmed = site
        .post(
            "/api/auth/second-factor/confirmation",
            Some(&session),
            json!({"code":totp(secret,0)}),
        )
        .await;
    let recovery = confirmed.body["data"]["recoveryCodes"][0].as_str().unwrap();
    let signed_in = site.login(email, PASSWORD, Some(recovery)).await.access();
    let token = Some(signed_in.as_str());
    let response = site.post(options, token, json!({})).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.body);
    let registration = &response.body["data"];
    assert_eq!(registration["publicKey"]["rp"]["id"], "play.example.test");
    assert_eq!(
        registration["publicKey"]["authenticatorSelection"]["userVerification"],
        "required"
    );
    assert!(registration.get("state").is_none());
    let credential = device
        .do_registration(
            origin.clone(),
            serde_json::from_value(registration.clone()).unwrap(),
        )
        .unwrap();
    let id = credential.id.clone();
    let request =
        json!({"challengeId":registration["challengeId"],"name":"Laptop","credential":credential});
    let saved = site.post(finish, token, request.clone()).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_eq!(
        site.post(finish, token, request).await.code(),
        "second_factor_invalid"
    );
    assert_eq!(
        site.get(list, &signed_in).await.body["data"],
        json!({"available":true,"keys":[{"id":id,"name":"Laptop"}]})
    );

    let refused = site.login(email, "IncorrectPassword1", None).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    assert!(refused.body["data"]["passkey"].is_null());
    let mut assertion = |answer: Answer, origin: Url| {
        assert_eq!(answer.code(), "second_factor_required");
        let challenge = &answer.body["data"]["passkey"];
        assert_eq!(
            challenge["publicKey"]["userVerification"], "required",
            "{}",
            answer.body
        );
        assert!(challenge.get("state").is_none());
        let signed = device
            .do_authentication(origin, serde_json::from_value(challenge.clone()).unwrap())
            .unwrap();
        format!(
            "webauthn:{}",
            json!({"challengeId":challenge["challengeId"],"credential":signed})
        )
    };
    let other = Url::parse("https://play.example.test:8443").unwrap();
    let wrong = assertion(site.login(email, PASSWORD, None).await, other);
    assert_eq!(
        site.login(email, PASSWORD, Some(&wrong)).await.code(),
        "second_factor_invalid"
    );
    let code = assertion(site.login(email, PASSWORD, None).await, origin.clone());
    let verified = site.login(email, PASSWORD, Some(&code)).await.access();
    assert_eq!(
        site.get("/api/auth/session", &verified).await.body["data"]["secondFactorVerified"],
        true
    );
    assert_eq!(
        site.login(email, PASSWORD, Some(&code)).await.code(),
        "second_factor_invalid"
    );

    site.sql
        .batch_execute("UPDATE auth_sessions SET authenticated_at = now() - interval '11 minutes'")
        .await
        .unwrap();
    let stale = site
        .post(
            "/api/auth/passkeys/remove",
            Some(&verified),
            json!({"id":id}),
        )
        .await;
    assert_eq!(stale.code(), "step_up_required");
    let step = "/api/auth/step-up";
    let challenge = site
        .post(step, Some(&verified), json!({"password":PASSWORD}))
        .await;
    let proof = assertion(challenge, origin.clone());
    let renewed = site
        .post(
            step,
            Some(&verified),
            json!({"password":PASSWORD,"code":proof}),
        )
        .await;
    assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
    let outstanding = assertion(site.login(email, PASSWORD, None).await, origin);
    let removed = site
        .post(
            "/api/auth/passkeys/remove",
            Some(&verified),
            json!({"id":id}),
        )
        .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.body);
    assert_eq!(
        site.login(email, PASSWORD, Some(&outstanding)).await.code(),
        "second_factor_invalid"
    );
    let fallback = site.login(email, PASSWORD, None).await;
    assert_eq!(fallback.code(), "second_factor_required");
    assert!(fallback.body["data"]["passkey"].is_null());
    let backup = confirmed.body["data"]["recoveryCodes"][1].as_str().unwrap();
    site.login(email, PASSWORD, Some(backup)).await.access();
}

#[tokio::test(flavor = "multi_thread")]
async fn second_factor_codes_work_once() {
    let site = Site::open().await;
    let session = site.register("Alice").await.access();
    let enrol = |password: &'static str| {
        site.post(
            "/api/auth/second-factor/enrolment",
            Some(&session),
            json!({"password": password}),
        )
    };
    assert_eq!(enrol("WrongPassword1").await.code(), "password_incorrect");
    let enrolment = enrol(PASSWORD).await;
    let secret = enrolment.body["data"]["secret"]
        .as_str()
        .unwrap()
        .to_string();
    // Nothing is protected before the first valid code.
    assert_eq!(
        site.login("alice@example.test", PASSWORD, None)
            .await
            .status,
        StatusCode::OK
    );
    let confirm = |code: String| {
        site.post(
            "/api/auth/second-factor/confirmation",
            Some(&session),
            json!({"code": code}),
        )
    };
    assert_eq!(
        confirm("abcdef".to_string()).await.code(),
        "second_factor_invalid"
    );
    let first_code = totp(&secret, 0);
    let confirmed = confirm(first_code.clone()).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.body);
    let codes: Vec<String> =
        serde_json::from_value(confirmed.body["data"]["recoveryCodes"].clone()).unwrap();
    assert_eq!(codes.len(), 10);
    assert_eq!(enrol(PASSWORD).await.status, StatusCode::CONFLICT);

    let sign_in = |code: String| async {
        let code = code;
        site.login("alice@example.test", PASSWORD, Some(&code))
            .await
    };
    let missing = site.login("alice@example.test", PASSWORD, None).await;
    assert_eq!(missing.status, StatusCode::FORBIDDEN);
    assert_eq!(missing.code(), "second_factor_required");
    assert!(missing.headers.get(ACCESS_TOKEN_HEADER).is_none());
    // A wrong password does not reveal that there is a second factor.
    let wrong = site
        .login("alice@example.test", "WrongPassword1", None)
        .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    // The code that confirmed the enrolment is used up.
    assert_eq!(sign_in(first_code).await.code(), "second_factor_invalid");
    let next_code = totp(&secret, 1);
    let verified = sign_in(next_code.clone()).await.access();
    assert_eq!(sign_in(next_code).await.code(), "second_factor_invalid");
    let state = site.get("/api/auth/session", &verified).await;
    assert_eq!(state.body["data"]["secondFactorVerified"], true);

    // Of two simultaneous uses of one code, one is accepted.
    site.sql
        .batch_execute("UPDATE auth_second_factors SET last_used_step = 0")
        .await
        .unwrap();
    let code = totp(&secret, 0);
    let (left, right) = tokio::join!(sign_in(code.clone()), sign_in(code));
    let accepted = [&left, &right]
        .iter()
        .filter(|answer| answer.status == StatusCode::OK)
        .count();
    assert_eq!(accepted, 1, "{} {}", left.status, right.status);

    assert_eq!(sign_in(codes[0].clone()).await.status, StatusCode::OK);
    assert_eq!(
        sign_in(codes[0].clone()).await.code(),
        "second_factor_invalid"
    );

    // Neither the secret nor a recovery code is stored readably.
    let stored: String = site
        .sql
        .query_one(
            "SELECT (SELECT string_agg(factor::TEXT, '') FROM auth_second_factors AS factor)
                 || (SELECT string_agg(code::TEXT, '') FROM auth_recovery_codes AS code)",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let digest = platform_auth::refresh_token_digest(&codes[1].replace('-', ""));
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    for readable in [&secret, &codes[1], &codes[1].replace('-', ""), &hex] {
        assert!(!stored.contains(readable.as_str()));
    }

    let remove = |code: String| {
        site.post(
            "/api/auth/second-factor/removal",
            Some(&verified),
            json!({"password": PASSWORD, "code": code}),
        )
    };
    assert_eq!(
        remove("000000".to_string()).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(remove(codes[2].clone()).await.status, StatusCode::OK);
    assert_eq!(
        site.login("alice@example.test", PASSWORD, None)
            .await
            .status,
        StatusCode::OK
    );
    for template in ["second_factor_enabled", "second_factor_removed"] {
        let query =
            format!("SELECT COUNT(*) FROM communication_outbox WHERE template_key = '{template}'");
        assert_eq!(site.count(&query).await, 1, "{template}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_codes_block_the_second_factor() {
    let site = Site::open().await;
    let session = site.register("Alice").await.access();
    let enrolment = site
        .post(
            "/api/auth/second-factor/enrolment",
            Some(&session),
            json!({"password": PASSWORD}),
        )
        .await;
    let secret = enrolment.body["data"]["secret"].as_str().unwrap();
    site.post(
        "/api/auth/second-factor/confirmation",
        Some(&session),
        json!({"code": totp(secret, 0)}),
    )
    .await;
    for _ in 0..5 {
        let answer = site
            .login("alice@example.test", PASSWORD, Some("notacode"))
            .await;
        assert_eq!(answer.code(), "second_factor_invalid");
    }
    let right = totp(secret, 1);
    let blocked = site
        .login("alice@example.test", PASSWORD, Some(&right))
        .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test(flavor = "multi_thread")]
async fn sensitive_actions_need_a_recent_proof_of_this_session() {
    let site = Site::open().await;
    let session = site.register("Alice").await.access();
    let renew = || {
        site.post(
            "/api/auth/second-factor/recovery-codes",
            Some(&session),
            json!({}),
        )
    };
    // There is no second factor, but the proof is accepted.
    assert_eq!(renew().await.status, StatusCode::CONFLICT);
    site.sql
        .batch_execute("UPDATE auth_sessions SET authenticated_at = now() - interval '11 minutes'")
        .await
        .unwrap();
    let stale = renew().await;
    assert_eq!(stale.status, StatusCode::FORBIDDEN);
    assert_eq!(stale.code(), "step_up_required");
    // Proving it in another session does not help this one.
    site.login("alice@example.test", PASSWORD, None).await;
    assert_eq!(renew().await.code(), "step_up_required");
    let step_up = |password: &'static str| {
        site.post(
            "/api/auth/step-up",
            Some(&session),
            json!({"password": password}),
        )
    };
    assert_eq!(step_up("WrongPassword1").await.code(), "password_incorrect");
    assert_eq!(renew().await.code(), "step_up_required");
    assert_eq!(step_up(PASSWORD).await.status, StatusCode::OK);
    assert_eq!(renew().await.status, StatusCode::CONFLICT);
}

/// IDN-022 and PRV-006: the password alone changes nothing that the second
/// factor protects. A code or a recovery code opens it, for ten minutes.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_has_a_second_factor_needs_it_for_password_address_and_erasure() {
    let site = Site::open().await;
    let session = site.register("Alice").await.access();
    let post = |path: &'static str, body: Value| site.post(path, Some(&session), body);
    let enrolment = post(
        "/api/auth/second-factor/enrolment",
        json!({"password": PASSWORD}),
    )
    .await;
    let secret = enrolment.body["data"]["secret"].as_str().unwrap();
    let confirmed = post(
        "/api/auth/second-factor/confirmation",
        json!({"code": totp(secret, 0)}),
    )
    .await;
    let codes: Vec<String> =
        serde_json::from_value(confirmed.body["data"]["recoveryCodes"].clone()).unwrap();
    let later = || async {
        site.sql
            .batch_execute(
                "UPDATE auth_sessions SET authenticated_at = now() - interval '11 minutes'",
            )
            .await
            .unwrap();
    };
    let email = |to: &str| {
        post(
            "/api/auth/email/change",
            json!({"email": to, "password": PASSWORD}),
        )
    };
    let erase = |key: &str| {
        post(
            "/api/privacy/requests",
            json!({"requestType": "erasure", "idempotencyKey": key,
                   "confirmation": "ERASE MY ACCOUNT", "password": PASSWORD}),
        )
    };
    let password = || {
        post(
            "/api/auth/password/change",
            json!({"currentPassword": PASSWORD, "newPassword": NEW_PASSWORD}),
        )
    };

    later().await;
    assert_eq!(email("new@example.test").await.code(), "step_up_required");
    assert_eq!(password().await.code(), "step_up_required");
    assert_eq!(erase("two-factor-0001").await.code(), "step_up_required");
    let changed = "SELECT (SELECT COUNT(*) FROM gdpr_requests)
        + (SELECT COUNT(*) FROM auth_action_tokens WHERE purpose = 'email_change')";
    assert_eq!(site.count(changed).await, 0);
    // The password again is no second factor.
    let step_up = |body: Value| post("/api/auth/step-up", body);
    assert_eq!(
        step_up(json!({"password": PASSWORD})).await.code(),
        "second_factor_required"
    );
    assert_eq!(email("new@example.test").await.code(), "step_up_required");

    // Whoever lost the device has the recovery codes.
    let proved = step_up(json!({"password": PASSWORD, "code": codes[0]})).await;
    assert_eq!(proved.status, StatusCode::OK, "{}", proved.body);
    assert_eq!(email("new@example.test").await.status, StatusCode::ACCEPTED);
    let erased = erase("two-factor-0002").await;
    assert_eq!(erased.status, StatusCode::OK, "{}", erased.body);
    assert_eq!(password().await.status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn restricted_players_reach_their_privacy_functions_only() {
    let site = Site::open().await;
    let before = site.register("Alice").await.access();
    assert_eq!(site.get(GAME_ROUTE, &before).await.status, StatusCode::OK);
    site.sql
        .batch_execute(
            "UPDATE users SET privacy_restriction_active = TRUE, privacy_restricted_at = now()",
        )
        .await
        .unwrap();
    assert!(!site.is_live(&before).await);

    let login = site.login("alice@example.test", PASSWORD, None).await;
    let session = login.access();
    for path in [GAME_ROUTE, "/api/account/profile", "/api/messages"] {
        let refused = site.get(path, &session).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(refused.code(), "account_restricted", "{path}");
    }
    let privacy = site.get("/api/privacy/requests", &session).await;
    assert_eq!(privacy.status, StatusCode::OK, "{}", privacy.body);
    let state = site.get("/api/auth/session", &session).await;
    assert_eq!(state.body["data"]["restricted"], true);
    let refreshed = site
        .post(
            "/api/auth/refresh",
            None,
            json!({"refreshToken": login.refresh()}),
        )
        .await
        .access();

    site.sql
        .batch_execute(
            "UPDATE users SET privacy_restriction_active = FALSE, privacy_restricted_at = NULL",
        )
        .await
        .unwrap();
    assert!(!site.is_live(&refreshed).await);
    let lifted = site
        .login("alice@example.test", PASSWORD, None)
        .await
        .access();
    assert_eq!(site.get(GAME_ROUTE, &lifted).await.status, StatusCode::OK);
}

/// The whole way with real sessions: ask for the restriction, sign in again,
/// lift it, sign in once more and play.
#[tokio::test(flavor = "multi_thread")]
async fn a_restricted_player_signs_in_lifts_the_restriction_and_plays() {
    let site = Site::open().await;
    let before = site.register("Alice").await.access();
    let asked = site
        .post(
            "/api/privacy/requests",
            Some(&before),
            json!({
                "requestType": "restriction",
                "idempotencyKey": "identity-restriction-0001",
                "confirmation": "RESTRICT MY ACCOUNT"
            }),
        )
        .await;
    assert_eq!(asked.status, StatusCode::OK, "{}", asked.body);
    let database = site.db.database();
    let jobs = database
        .claim_privacy_jobs("identity-worker", None, 1, 60)
        .await
        .unwrap();
    assert!(database
        .complete_privacy_restriction_job(jobs[0].id, "identity-worker")
        .await
        .unwrap());
    assert!(!site.is_live(&before).await);

    let restricted = site
        .login("alice@example.test", PASSWORD, None)
        .await
        .access();
    let game = site.get(GAME_ROUTE, &restricted).await;
    assert_eq!(game.status, StatusCode::FORBIDDEN);
    assert_eq!(game.code(), "account_restricted");
    let order = site
        .post(
            "/api/planets/1/build",
            Some(&restricted),
            json!({"buildingType": "metal_mine"}),
        )
        .await;
    assert_eq!(order.status, StatusCode::FORBIDDEN);
    assert_eq!(order.code(), "account_restricted");
    // High contrast stays on the pages that are left to them.
    let look = site.get("/api/themes/current", &restricted).await;
    assert_eq!(look.status, StatusCode::OK, "{}", look.body);
    assert_eq!(look.body["data"]["chatAllowed"], false);
    let state = site.get("/api/privacy/restriction", &restricted).await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.body);
    assert_eq!(state.body["data"]["active"], true);

    let released = site
        .post(
            "/api/privacy/restriction/release",
            Some(&restricted),
            json!({}),
        )
        .await;
    assert_eq!(released.status, StatusCode::OK, "{}", released.body);
    assert_eq!(released.body["data"]["active"], false);
    // Lifting it changes what a session may do, so the old one ends.
    assert!(!site.is_live(&restricted).await);

    let after = site
        .login("alice@example.test", PASSWORD, None)
        .await
        .access();
    assert_eq!(site.get(GAME_ROUTE, &after).await.status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn role_changes_and_bans_end_sessions_and_erasure_removes_credentials() {
    let site = Site::open().await;
    let mut session = site.register("Alice").await.access();
    // Somebody else stays superadmin, because the last one cannot be removed.
    site.sql
        .batch_execute(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Owner', 'owner@example.test', '!test!', 1);
             INSERT INTO staff_role_grants (user_id, role_id, reason)
             SELECT users.id, roles.id, 'test' FROM users, roles
             WHERE users.username = 'Owner' AND roles.name = 'superadmin'",
        )
        .await
        .unwrap();
    let ban = "UPDATE users SET is_banned = TRUE WHERE username = 'Alice'";
    for change in [
        "INSERT INTO staff_role_grants (user_id, role_id, reason)
         SELECT users.id, roles.id, 'test' FROM users, roles
         WHERE users.username = 'Alice' AND roles.name = 'superadmin'",
        "DELETE FROM staff_role_grants USING users
         WHERE users.id = user_id AND users.username = 'Alice'",
        ban,
    ] {
        assert!(site.is_live(&session).await, "{change}");
        site.sql.batch_execute(change).await.unwrap();
        assert!(!site.is_live(&session).await, "{change}");
        if change != ban {
            session = site
                .login("alice@example.test", PASSWORD, None)
                .await
                .access();
        }
    }
    // Only the right password hears of the ban.
    for (password, status) in [
        (PASSWORD, StatusCode::FORBIDDEN),
        ("WrongHorse1", StatusCode::UNAUTHORIZED),
    ] {
        let answer = site.login("alice@example.test", password, None).await;
        assert_eq!(answer.status, status);
    }

    site.sql
        .batch_execute(
            "INSERT INTO auth_second_factors
                (user_id, secret_key_id, secret_nonce, secret_ciphertext)
             SELECT id, 'k', decode(repeat('00', 12), 'hex'), decode(repeat('00', 36), 'hex')
             FROM users WHERE username = 'Alice'",
        )
        .await
        .unwrap();
    let credentials = "SELECT (SELECT COUNT(*) FROM auth_action_tokens)
                            + (SELECT COUNT(*) FROM auth_second_factors)";
    assert_eq!(site.count(credentials).await, 2);
    // Erasure keeps the row. The foreign key to the request and the other
    // fields it sets are tested with privacy; here only the trigger matters.
    site.sql
        .batch_execute(
            "ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent;
             UPDATE users SET privacy_erased_at = now() WHERE username = 'Alice'",
        )
        .await
        .unwrap();
    assert_eq!(site.count(credentials).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unreachable_session_store_refuses_with_503() {
    let site = Site::open().await;
    let session = site.register("Alice").await.access();
    let offline = build_router_with_dependencies(
        "identity-offline-test",
        Some(site.db.database()),
        AccountRepository::unavailable("connection refused by db-host"),
    );
    let response = offline
        .oneshot(
            Request::get(GAME_ROUTE)
                .header(header::AUTHORIZATION, format!("Bearer {session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
    assert!(!String::from_utf8_lossy(&body).contains("db-host"));
}

/// IDN-015: enough to recognise a session, and not more.
#[tokio::test(flavor = "multi_thread")]
async fn the_session_list_names_device_and_coarse_address() {
    const FIREFOX: &str =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
    const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) \
        AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";
    let site = Site::open().await;
    site.register("Alice").await;
    let send = |path: &'static str, agent: &'static str, from: &'static str, body: Value| {
        let mut request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::USER_AGENT, agent)
            .header("x-forwarded-for", from)
            .body(Body::from(body.to_string()))
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from((PROXY, 40_000))));
        let app = site.app.clone();
        async move {
            let response = app.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            response.headers().clone()
        }
    };
    let password = json!({"email": "alice@example.test", "password": PASSWORD});
    let first = send("/api/auth/login", FIREFOX, "203.0.113.77", password.clone()).await;
    send(
        "/api/auth/login",
        IPHONE,
        "2001:db8:12:34:56:78:9a:bc",
        password,
    )
    .await;
    let token = first[ACCESS_TOKEN_HEADER].to_str().unwrap();
    let list = site.get("/api/auth/sessions", token).await;
    let seen: Vec<(Value, Value)> = list.body["data"]
        .as_array()
        .unwrap()
        .iter()
        .take(2)
        .map(|session| (session["deviceLabel"].clone(), session["address"].clone()))
        .collect();
    assert_eq!(
        seen,
        [
            (json!("Safari on iPhone"), json!("2001:db8:12::/48")),
            (json!("Firefox on Windows"), json!("203.0.113.0/24")),
        ]
    );
    assert_eq!(list.body["data"][1]["current"], true);
    // The whole address and the browser's own words are nowhere.
    let kept = site
        .count(
            "SELECT COUNT(*) FROM auth_sessions AS session
             WHERE session::TEXT ~ '203.0.113.77|9a:bc|Mozilla|rv:140'",
        )
        .await;
    assert_eq!(kept, 0);

    // A renewal from elsewhere moves the address, and no list of places grows.
    let refresh = first[REFRESH_TOKEN_HEADER].to_str().unwrap();
    let renewed = send(
        "/api/auth/refresh",
        FIREFOX,
        "198.51.100.9",
        json!({ "refreshToken": refresh }),
    )
    .await;
    let token = renewed[ACCESS_TOKEN_HEADER].to_str().unwrap();
    let list = site.get("/api/auth/sessions", token).await;
    let current = list.body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["current"] == true)
        .unwrap();
    assert_eq!(current["address"], "198.51.100.0/24");
    assert_eq!(current["deviceLabel"], "Firefox on Windows");

    // A new password starts a new session on the same device.
    let changed = site
        .post(
            "/api/auth/password/change",
            Some(token),
            json!({"currentPassword": PASSWORD, "newPassword": NEW_PASSWORD}),
        )
        .await;
    let list = site.get("/api/auth/sessions", &changed.access()).await;
    let current = &list.body["data"][0];
    assert_eq!(current["deviceLabel"], "Firefox on Windows");
    assert_eq!(current["address"], "198.51.100.0/24");
}

#[tokio::test(flavor = "multi_thread")]
async fn email_login_is_opt_in_password_bound_and_one_use() {
    let site = Site::open().await;
    let session = site.register("Alice").await.access();
    let path = "/api/auth/second-factor/email-login";
    let enable = || {
        site.post(
            path,
            Some(&session),
            json!({"password":PASSWORD,"enabled":true}),
        )
    };
    assert_ne!(enable().await.status, StatusCode::OK);
    let verify = site.mailed_token("email_verification").await;
    assert_eq!(
        site.post("/api/auth/email/verify", None, json!({"token":verify}))
            .await
            .status,
        StatusCode::OK
    );
    let enabled = enable().await;
    assert_eq!(enabled.status, StatusCode::OK, "{}", enabled.body);
    let email = "alice@example.test";
    let challenge = site.login(email, PASSWORD, None).await;
    assert_eq!(challenge.code(), "second_factor_required");
    assert_eq!(challenge.body["data"]["emailLogin"], true);
    assert_eq!(challenge.body["data"]["enrolledApp"], false);
    assert_eq!(
        site.login(email, "WrongPassword1", Some("email:send"))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        site.count("SELECT COUNT(*) FROM auth_action_tokens WHERE purpose='email_login'")
            .await,
        0
    );
    let sent = site.login(email, PASSWORD, Some("email:send")).await;
    assert_eq!(sent.code(), "email_login_sent", "{}", sent.body);
    assert!(sent.headers.get(ACCESS_TOKEN_HEADER).is_none());
    assert_eq!(
        site.login(email, PASSWORD, Some("email:send")).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    let token = site.mailed_token("email_login").await;
    let proof = format!("email:{token}");
    let signed = site.login(email, PASSWORD, Some(&proof)).await;
    assert_eq!(signed.status, StatusCode::OK, "{}", signed.body);
    assert_eq!(
        site.get("/api/auth/session", &signed.access()).await.body["data"]["secondFactorVerified"],
        false
    );
    assert_eq!(
        site.login(email, PASSWORD, Some(&proof)).await.code(),
        "second_factor_invalid"
    );
}
