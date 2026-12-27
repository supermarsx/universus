//! Computer players for staff, over HTTP (BOT-003, BOT-010).

use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::Request;
use axum::Router;
use platform_db::{AccountCreateInput, AuthSessionCreateInput, Database};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

struct Site {
    db: TestDatabase,
    database: Database,
    admin: Router,
}

impl Site {
    async fn open() -> Self {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        let db = TestDatabase::create().await;
        let database = db.database();
        Self {
            admin: app_admin_api::build_router(AppState::new(database.clone())),
            database,
            db,
        }
    }

    /// A signed-in account; with a role, also at the admin site.
    async fn sign_in(&self, name: &str, role: Option<&str>) -> String {
        let account = self
            .database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{}@example.test", name.to_lowercase()),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
        if let Some(role) = role {
            self.db
                .grant_staff_role(account.id.parse().unwrap(), role)
                .await;
        }
        let session = platform_auth::generate_secure_id();
        let issue = self
            .database
            .create_auth_session(AuthSessionCreateInput {
                account_id: account.id,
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
            self.db.open_staff_session(&session).await;
        }
        platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            "player",
            Some(issue.principal.universe_id),
            &session,
            issue.principal.auth_epoch,
        )
        .unwrap()
    }

    async fn ask(&self, route: &str, token: &str, body: Option<Value>) -> (u16, Value) {
        let (method, path) = route.split_once(' ').unwrap();
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .unwrap();
        let answer = self.admin.clone().oneshot(request).await.unwrap();
        let status = answer.status().as_u16();
        let body = hyper::body::to_bytes(answer.into_body()).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    async fn number(&self, sql: &str) -> i64 {
        self.db
            .client()
            .await
            .query_one(sql, &[])
            .await
            .unwrap()
            .get(0)
    }
}

/// With a command of its own and a reason.
fn command(mut body: Value) -> Option<Value> {
    body["commandId"] = json!(platform_auth::generate_secure_id());
    body["reason"] = json!("A test");
    Some(body)
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_run_the_bots_over_http() {
    let site = Site::open().await;
    let chief = site.sign_in("Chief", Some("superadmin")).await;
    let create = json!({"universeId": 1, "count": 3, "personality": "miner", "difficulty": 7});

    for (name, role) in [("Player", None), ("Mod", Some("mod"))] {
        let token = site.sign_in(name, role).await;
        for (route, body) in [
            ("GET /api/admin/bots", None),
            ("GET /api/admin/bots/overview", None),
            ("POST /api/admin/bots", command(create.clone())),
            (
                "POST /api/admin/bots/pause",
                command(json!({"all": true, "paused": true})),
            ),
            ("POST /api/admin/bots/remove", command(json!({"all": true}))),
        ] {
            let (status, answer) = site.ask(route, &token, body).await;
            assert!(matches!(status, 401 | 403), "{name} {route}: {answer}");
        }
    }
    assert_eq!(site.number("SELECT COUNT(*) FROM bots").await, 0);

    let first = command(create);
    let (status, made) = site
        .ask("POST /api/admin/bots", &chief, first.clone())
        .await;
    assert_eq!(status, 200, "{made}");
    let bots = made["data"]["bots"].as_array().unwrap();
    assert_eq!(bots.len(), 3);
    assert!(bots
        .iter()
        .all(|bot| bot["username"].as_str().unwrap().ends_with(" [BOT]")));
    // The same request again, as after a lost answer.
    let (status, again) = site.ask("POST /api/admin/bots", &chief, first).await;
    assert_eq!((status, &again), (200, &made));
    assert_eq!(site.number("SELECT COUNT(*) FROM bots").await, 3);

    let id = bots[0]["id"].as_i64().unwrap();
    let (status, list) = site.ask("GET /api/admin/bots", &chief, None).await;
    assert_eq!(status, 200);
    assert_eq!(list["data"]["bots"][0]["canViewGame"], true, "{list}");
    for (query, expected) in [
        ("", None),
        ("?bot=true", Some(true)),
        ("?bot=false", Some(false)),
    ] {
        let (status, page) = site
            .ask(&format!("GET /api/admin/users{query}"), &chief, None)
            .await;
        assert_eq!(status, 200, "{page}");
        let rows = page["data"]["players"].as_array().unwrap();
        let bots = rows.iter().filter(|row| row["isBot"] == true).count();
        assert_eq!(bots, if expected == Some(false) { 0 } else { 3 });
        assert_eq!(rows.len() > bots, expected != Some(true));
        for row in rows {
            assert!(row["isBot"].is_boolean());
            if row["isBot"] == true {
                assert_eq!(row["canViewGame"], true, "{row}");
            }
        }
    }
    let (status, view) = site
        .ask(
            &format!("POST /api/admin/users/{id}/view"),
            &chief,
            command(json!({})),
        )
        .await;
    assert_eq!(status, 200, "{view}");
    let view_id = view["data"]["viewId"].as_i64().unwrap();
    let (status, ended) = site
        .ask(
            &format!("POST /api/admin/views/{view_id}/end"),
            &chief,
            command(json!({})),
        )
        .await;
    assert_eq!(status, 200, "{ended}");
    let (status, answer) = site
        .ask(
            &format!("PATCH /api/admin/bots/{id}"),
            &chief,
            command(json!({"personality": "trader", "showBadge": false, "activeFromHour": 6, "activeHours": 12})),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    for (route, body) in [
        (format!("PATCH /api/admin/bots/{id}"), json!({})),
        (
            format!("PATCH /api/admin/bots/{id}"),
            json!({"difficulty": 0}),
        ),
        (
            "POST /api/admin/bots/remove".to_string(),
            json!({"universeId": 1, "all": true}),
        ),
        ("POST /api/admin/bots/remove".to_string(), json!({})),
    ] {
        let (status, answer) = site.ask(&route, &chief, command(body)).await;
        assert_eq!(status, 400, "{route}: {answer}");
    }

    let list = async |query: &str| {
        let (status, answer) = site
            .ask(&format!("GET /api/admin/bots{query}"), &chief, None)
            .await;
        assert_eq!(status, 200, "{answer}");
        answer["data"].clone()
    };
    let all = list("?universeId=1").await;
    println!("{all:#}");
    let changed = &all["bots"][0];
    assert_eq!(changed["showBadge"], false);
    assert!(!changed["username"].as_str().unwrap().ends_with(" [BOT]"));
    assert_eq!(all["bots"][1]["showBadge"], true);
    assert_eq!(
        (&changed["personality"], &changed["activeHours"]),
        (&json!("trader"), &json!(12))
    );
    assert_eq!(
        (&changed["difficulty"], &changed["planets"]),
        (&json!(7), &json!(1))
    );
    let page = list("?limit=2").await;
    assert_eq!(page["bots"].as_array().unwrap().len(), 2);
    let rest = list(&format!("?limit=2&after={}", page["nextAfter"])).await;
    assert_eq!(rest["bots"].as_array().unwrap().len(), 1);
    assert_eq!(rest["nextAfter"], Value::Null);

    for (route, body) in [
        (format!("POST /api/admin/bots/{id}/pause"), json!({})),
        (
            "POST /api/admin/bots/pause".to_string(),
            json!({"universeId": 1, "paused": true}),
        ),
        (
            "POST /api/admin/bots/pause".to_string(),
            json!({"all": true, "paused": true}),
        ),
    ] {
        let (status, answer) = site.ask(&route, &chief, command(body)).await;
        assert_eq!(status, 200, "{route}: {answer}");
    }
    let (_, overview) = site.ask("GET /api/admin/bots/overview", &chief, None).await;
    println!("{overview:#}");
    assert_eq!(overview["data"]["enabled"], false);
    let universe = &overview["data"]["universes"][0];
    assert_eq!(universe["enabled"], false);
    assert_eq!(
        (&universe["paused"], &universe["pausedBots"]),
        (&json!(true), &json!(1))
    );

    let (status, turns) = site
        .ask(&format!("GET /api/admin/bots/{id}/turns"), &chief, None)
        .await;
    assert_eq!(
        (status, &turns["data"]["turns"]),
        (200, &json!([])),
        "{turns}"
    );
    let (status, _) = site
        .ask("GET /api/admin/bots/999999/turns", &chief, None)
        .await;
    assert_eq!(status, 404);

    let (status, answer) = site
        .ask(
            &format!("POST /api/admin/bots/{id}/remove"),
            &chief,
            command(json!({})),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        list("?state=removing").await["bots"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // A bot has no place among the staff.
    let role = site
        .number("SELECT id::BIGINT FROM roles WHERE name = 'support'")
        .await;
    let (status, answer) = site
        .ask(
            &format!("POST /api/admin/staff/{id}/roles"),
            &chief,
            Some(json!({"roleId": role, "reason": "A test"})),
        )
        .await;
    assert_eq!(status, 409, "{answer}");
    assert!(answer.to_string().contains("account_is_a_bot"), "{answer}");
    // Taking bots away needs a fresh proof of who asks.
    site.db
        .client()
        .await
        .batch_execute(
            "UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '3 hours',
                    second_factor_at = now() - INTERVAL '3 hours'",
        )
        .await
        .unwrap();
    let (status, answer) = site
        .ask(
            "POST /api/admin/bots/remove",
            &chief,
            command(json!({"all": true})),
        )
        .await;
    assert_eq!(status, 403, "{answer}");
    assert_eq!(
        site.number("SELECT COUNT(*) FROM bots WHERE state = 'removing'")
            .await,
        1
    );
    // Everything is on record.
    assert_eq!(
        site.number(
            "SELECT COUNT(DISTINCT action) FROM staff_audit_log
             WHERE action IN ('bot.create', 'bot.configure', 'bot.pause', 'bot.remove')
               AND result = 'done' AND reason = 'A test'"
        )
        .await,
        4
    );
}
