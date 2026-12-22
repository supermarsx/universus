//! A banned player without a session appeals over HTTP, and nobody learns from
//! any answer that somebody else was flagged.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU8, Ordering};

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::auth_guard::with_client_address;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Request};
use axum::Router;
use platform_auth::{TrustedProxies, ACCESS_TOKEN_HEADER};
use platform_db::{Database, RuleBan};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

const PASSWORD: &str = "CorrectHorse1";

struct Site {
    app: Router,
    database: Database,
    sql: tokio_postgres::Client,
    _db: TestDatabase,
    /// Each appeal comes from another address: one may send five an hour.
    appeals: AtomicU8,
}

struct Player {
    id: i32,
    email: String,
    token: String,
}

impl Site {
    async fn open() -> Self {
        for (name, value) in [
            ("UNIVERSUS_ENV", "test"),
            ("JWT_SECRET", "integration-only-jwt-secret"),
            ("AUTH_ALLOW_LEGACY_HS256", "true"),
        ] {
            std::env::set_var(name, value);
        }
        let db = TestDatabase::create().await;
        let database = db.database();
        let app = with_client_address(
            build_router_with_dependencies(
                "appeals-test",
                Some(database.clone()),
                AccountRepository::from_environment(Some(database.clone())),
            ),
            TrustedProxies::parse("10.9.0.2").unwrap(),
        );
        Self {
            app,
            database,
            sql: db.client().await,
            _db: db,
            appeals: AtomicU8::new(1),
        }
    }

    async fn send(&self, route: &str, token: Option<&str>, body: Value) -> (u16, Value, String) {
        let host = match route {
            "POST /api/appeals" => self.appeals.fetch_add(1, Ordering::Relaxed),
            _ => 1,
        };
        let address = &format!("198.51.100.{host}");
        let ((status, access), body) =
            platform_testkit::solving_challenges(body, |body| async move {
                let (method, path) = route.split_once(' ').unwrap();
                let mut request = Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-forwarded-for", address);
                if let Some(token) = token {
                    request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
                }
                let mut request = request.body(Body::from(body.to_string())).unwrap();
                request
                    .extensions_mut()
                    .insert(ConnectInfo(SocketAddr::from(([10, 9, 0, 2], 40_000))));
                let response = self.app.clone().oneshot(request).await.unwrap();
                let status = response.status().as_u16();
                let access = response
                    .headers()
                    .get(ACCESS_TOKEN_HEADER)
                    .map(|value| value.to_str().unwrap().to_string())
                    .unwrap_or_default();
                let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
                (
                    (status, access),
                    serde_json::from_slice(&bytes).unwrap_or_default(),
                )
            })
            .await;
        (status, body, access)
    }

    async fn player(&self, name: &str) -> Player {
        let email = format!("{name}@example.test");
        let body = platform_testkit::sign_up_body(name, &email, PASSWORD);
        let (status, body, token) = self.send("POST /api/auth/register", None, body).await;
        assert_eq!(status, 200, "{body}");
        let id = self
            .sql
            .query_one("SELECT id FROM users WHERE username = $1", &[&name])
            .await
            .unwrap()
            .get(0);
        Player { id, email, token }
    }

    async fn sign_in(&self, player: &Player) -> (u16, Value, String) {
        let body = json!({"email": player.email, "password": PASSWORD});
        self.send("POST /api/auth/login", None, body).await
    }

    async fn ban(&self, player: &Player) -> i32 {
        self.database
            .ban_for_rule(&RuleBan {
                user_id: player.id,
                rule_key: "repeated_violations",
                rule_version: 0,
                reason: "Automatic check: repeated breaches of the rules of play",
                evidence: json!({"findings": [{"otherId": 77, "ruleKey": "pushing"}]}),
                ends_at_unix: Some(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64
                        + 3_600,
                ),
            })
            .await
            .unwrap()
            .ban_id
    }

    async fn run(&self, sql: &str) {
        self.sql.batch_execute(sql).await.unwrap();
    }

    async fn text(&self, sql: &str) -> String {
        self.sql.query_one(sql, &[]).await.unwrap().get(0)
    }
}

fn answer(got: &(u16, Value, String)) -> (u16, &str) {
    (got.0, got.1["code"].as_str().unwrap_or_default())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_banned_player_appeals_without_a_session_and_only_the_own_ban() {
    let site = Site::open().await;
    let (alice, bobby) = (site.player("Alice").await, site.player("Bobby").await);
    let (alices, bobbys) = (site.ban(&alice).await, site.ban(&bobby).await);
    // The old session is over.
    let got = site
        .send(
            "GET /api/account/household",
            Some(&alice.token),
            json!(null),
        )
        .await;
    assert_eq!(got.0, 401);
    // No token for somebody who does not know the password.
    let wrong = json!({"email": alice.email, "password": "WrongPassword1"});
    let got = site.send("POST /api/auth/login", None, wrong).await;
    assert_eq!((got.0, &got.1["appealToken"]), (401, &Value::Null));

    let got = site.sign_in(&alice).await;
    assert_eq!(answer(&got), (403, "account_banned"));
    assert_eq!(got.1["appeal"], Value::Null);
    let shown = got.1.to_string();
    for secret in ["otherId", "pushing", "evidence", "Bobby"] {
        assert!(!shown.contains(secret), "{shown}");
    }
    let token = got.1["appealToken"].as_str().unwrap().to_string();

    // It is no session.
    let got = site
        .send("GET /api/account/household", Some(&token), json!(null))
        .await;
    assert_eq!(got.0, 401);
    // Every part of it is sealed: not the ban of Bobby, not a later end.
    let parts: Vec<&str> = token.split('.').collect();
    let later = (parts[3].parse::<i64>().unwrap() + 9_999).to_string();
    for (index, value) in [
        (1, bobby.id.to_string()),
        (2, bobbys.to_string()),
        (3, later),
        (4, String::new()),
    ] {
        let mut forged = parts.clone();
        forged[index] = &value;
        let body = json!({"token": forged.join("."), "text": "Let me in"});
        let got = site.send("POST /api/appeals", None, body).await;
        assert_eq!(answer(&got), (403, "appeal_token_invalid"), "{index}");
    }
    for body in [
        json!({}),
        json!({"token": token}),
        json!({"token": 1, "text": "x"}),
    ] {
        assert_eq!(site.send("POST /api/appeals", None, body).await.0, 400);
    }
    let long = json!({"token": token, "text": "x".repeat(2_001)});
    assert_eq!(
        answer(&site.send("POST /api/appeals", None, long).await),
        (400, "text")
    );

    let file = json!({"token": token, "text": "My brother and I share the computer."});
    let got = site.send("POST /api/appeals", None, file.clone()).await;
    assert_eq!(got.0, 201, "{}", got.1);
    assert_eq!(got.1["data"]["appeal"]["status"], "open");
    let got = site.send("POST /api/appeals", None, file).await;
    assert_eq!(answer(&got), (409, "already_appealed"));
    assert_eq!(
        site.text("SELECT string_agg(ban_id || ' ' || user_id, ',') FROM ban_appeals")
            .await,
        format!("{alices} {}", alice.id)
    );

    // The answer is there, also at the next sign-in.
    site.run(
        "UPDATE ban_appeals SET status = 'rejected', decided_at = now(),
                decision_reason = 'The transfers were one-sided'",
    )
    .await;
    let got = site
        .send("POST /api/appeals/status", None, json!({"token": token}))
        .await;
    assert_eq!(got.1["data"]["appeal"]["status"], "rejected");
    let got = site.sign_in(&alice).await;
    assert_eq!(
        got.1["appeal"]["decisionReason"],
        "The transfers were one-sided"
    );

    // Too late for a ban that is over, and then there is nothing to appeal.
    let got = site.sign_in(&bobby).await;
    let token = got.1["appealToken"].as_str().unwrap().to_string();
    site.run("UPDATE account_suspensions SET expires_at = now() - INTERVAL '1 second'")
        .await;
    let late = json!({"token": token, "text": "Please"});
    let got = site.send("POST /api/appeals", None, late).await;
    assert_eq!(answer(&got), (409, "ban_over"));
    assert_eq!(site.sign_in(&bobby).await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_household_is_declared_and_says_nothing_about_others() {
    let site = Site::open().await;
    let (alice, bobby) = (site.player("Alice").await, site.player("Bobby").await);
    site.player("Carol").await;
    // One address for all, and never in clear.
    site.database.antiabuse_pass().await.unwrap();
    assert_eq!(
        site.text(
            "SELECT COUNT(*) || ' ' || COUNT(DISTINCT network_digest) || ' '
                    || BOOL_OR(antiabuse_access::TEXT LIKE '%198.51%') FROM antiabuse_access"
        )
        .await,
        "3 1 false"
    );
    let declare = |player: &Player, name: &str| {
        let (token, body) = (player.token.clone(), json!({"name": name}));
        let site = &site;
        async move {
            site.send("POST /api/account/household", Some(&token), body)
                .await
        }
    };
    declare(&bobby, "alice").await;
    site.run(
        "INSERT INTO antiabuse_findings (universe_id, user_id, rule_key, rule_version, severity,
                action, is_trial, evidence, covers_until)
         SELECT 1, id, 'pushing', 0, 3, 'flag', FALSE, '{}', now() FROM users
         WHERE username = 'Carol'",
    )
    .await;
    // Flagged, unknown, or having said the same: no difference but the name.
    let mut answers = Vec::new();
    for name in ["Carol", "Nobody", "Bobby"] {
        let (status, body, _) = declare(&alice, name).await;
        let entry = body["data"]["household"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name.to_lowercase())
            .unwrap();
        let mut fields: Vec<_> = entry.as_object().unwrap().keys().cloned().collect();
        fields.sort();
        answers.push((status, fields));
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[1], answers[2]);
    assert_eq!(answer(&declare(&alice, "ALICE").await), (400, "own_name"));
    for name in ["One", "Two"] {
        assert_eq!(declare(&alice, name).await.0, 200);
    }
    assert_eq!(
        answer(&declare(&alice, "Three").await),
        (409, "household_full")
    );
    let body = json!({"name": "Carol"});
    let got = site
        .send("DELETE /api/account/household", Some(&alice.token), body)
        .await;
    assert_eq!(got.1["data"]["household"].as_array().unwrap().len(), 4);
    let got = site
        .send(
            "GET /api/account/household",
            Some(&bobby.token),
            json!(null),
        )
        .await;
    assert_eq!(got.1["data"]["household"].as_array().unwrap().len(), 1);
}
