//! One admin API for several shards (SHD-015): lists of all of them, changes on
//! the one that is named, and staff whose account is on another one.

use app_admin_api::build_router;
use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use platform_db::{AuthSessionCreateInput, ShardConnection, ShardRouter, UniverseMover};
use platform_testkit::{TestDatabase, TestServer};
use serde_json::{json, Value};
use tower::ServiceExt;

struct Site {
    dbs: [TestDatabase; 2],
    router: ShardRouter,
    app: Router,
    /// Takes connections and never answers.
    _dead: std::net::TcpListener,
}

/// The universes that new databases come with.
const UNIVERSES: [i64; 2] = [1, 1_000_001];
/// An account of each shard has this number, as in databases that were in use
/// before they had a common directory.
const SAME_NUMBER: i32 = 5_000;

impl Site {
    async fn open(with_dead_shard: bool) -> Self {
        let dbs = [
            TestDatabase::create().await,
            TestServer::start().await.create_database().await,
        ];
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut shards = vec![
            connection("shard-1", dbs[0].connection_url()),
            connection("shard-2", dbs[1].connection_url()),
        ];
        if with_dead_shard {
            let address = dead.local_addr().unwrap();
            shards.push(connection(
                "shard-3",
                format!("postgres://nobody@{address}/none"),
            ));
        }
        let keeper =
            ShardRouter::connect(Some(&dbs[0].connection_url()), &shards[..2], vec![7; 32])
                .unwrap();
        keeper.start().await.unwrap();
        for shard in keeper.shards() {
            keeper.maintain_shard(shard).await.unwrap();
        }
        // Like the service: it asks the directory and does not keep it.
        let router = ShardRouter::connect_reader(Some(&dbs[0].connection_url()), &shards).unwrap();
        for (db, universe) in dbs.iter().zip(UNIVERSES) {
            db.client()
                .await
                .batch_execute(&format!(
                    "INSERT INTO users (id, username, email, password_hash, universe_id)
                     VALUES ({SAME_NUMBER}, 'twin{universe}', 'twin{universe}@example.test', 'x',
                             {universe})"
                ))
                .await
                .unwrap();
        }
        Self {
            app: build_router(AppState::sharded(router.clone())),
            dbs,
            router,
            _dead: dead,
        }
    }

    /// The access token of a new member of staff, whose admin site is open.
    async fn sign_in(&self, shard: usize, name: &str, role: &str) -> (i32, String) {
        let db = &self.dbs[shard];
        let user_id: i32 = db
            .client()
            .await
            .query_one(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 VALUES ($1::TEXT, $1::TEXT || '@example.test', '!test!', $2) RETURNING id",
                &[&name, &UNIVERSES[shard]],
            )
            .await
            .unwrap()
            .get(0);
        db.grant_staff_role(user_id, role).await;
        let issue = db
            .database()
            .create_auth_session(AuthSessionCreateInput {
                account_id: user_id.to_string(),
                session_id: platform_auth::generate_secure_id(),
                family_id: platform_auth::generate_secure_id(),
                refresh_token_digest: platform_auth::refresh_token_digest(name).to_vec(),
                refresh_expiry_seconds: 86_400,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![1; 32],
            })
            .await
            .unwrap();
        db.open_staff_session(&issue.session_id).await;
        let token = platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            "player",
            Some(issue.principal.universe_id),
            &issue.session_id,
            issue.principal.auth_epoch,
        )
        .unwrap();
        (user_id, token)
    }

    async fn call(
        &self,
        token: &str,
        method: &str,
        path: &str,
        header: Option<(&str, &str)>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json");
        if let Some((name, value)) = header {
            request = request.header(name, value);
        }
        let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
        let response = self
            .app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn number(&self, shard: usize, sql: &str) -> i64 {
        self.dbs[shard]
            .client()
            .await
            .query_one(sql, &[])
            .await
            .unwrap()
            .get(0)
    }
}

fn connection(shard_id: &str, database_url: String) -> ShardConnection {
    ShardConnection {
        shard_id: shard_id.to_string(),
        database_url,
    }
}

fn command(name: &str, mut body: Value) -> Value {
    body["commandId"] = json!(format!("command-{name}"));
    body["reason"] = json!("test");
    body
}

const SECOND: Option<(&str, &str)> = Some(("X-Universus-Shard", "shard-2"));

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn staff_see_all_shards_and_change_the_one_they_name() {
    let site = Site::open(true).await;
    let (staff_id, token) = site.sign_in(0, "Boss", "superadmin").await;

    let (status, body) = site
        .call(&token, "GET", "/api/admin/users", None, None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["unavailableShards"], json!(["shard-3"]));
    let users = body["data"]["players"].as_array().unwrap();
    let twins: Vec<_> = users
        .iter()
        .filter(|user| {
            user["id"] == json!(SAME_NUMBER) || user["id"] == json!(SAME_NUMBER.to_string())
        })
        .map(|user| user["shardId"].as_str().unwrap())
        .collect();
    assert_eq!(twins, ["shard-1", "shard-2"], "{body}");

    let block = format!("/api/admin/users/{SAME_NUMBER}/block");
    let body = |name: &str| Some(command(name, json!({"endsAtUnix": null})));
    let (status, answer) = site.call(&token, "POST", &block, None, body("one00")).await;
    assert_eq!(
        (status, &answer["error"]),
        (StatusCode::CONFLICT, &json!("shard_required"))
    );
    let (status, answer) = site
        .call(
            &token,
            "POST",
            &block,
            Some(("X-Universus-Universe", "1000001")),
            body("one01"),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let banned = format!("SELECT is_banned::INT::BIGINT FROM users WHERE id = {SAME_NUMBER}");
    assert_eq!(site.number(0, &banned).await, 0, "the other account 5000");
    assert_eq!(site.number(1, &banned).await, 1);
    let record = format!(
        "SELECT COUNT(*) FROM staff_audit_log
         WHERE actor_user_id = {staff_id} AND action = 'player.ban' AND result = 'done'
           AND 'superadmin' = ANY (actor_roles)"
    );
    assert_eq!(
        site.number(1, &record).await,
        1,
        "on record where it happened"
    );
    assert_eq!(site.number(0, &record).await, 0);

    // The same request again acts once, and the audit log shows where it was.
    let (status, _) = site
        .call(&token, "POST", &block, SECOND, body("one01"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(site.number(1, &record).await, 1);

    let (status, answer) = site
        .call(&token, "GET", "/api/admin/settings", SECOND, None)
        .await;
    assert_eq!(
        (status, &answer["error"]),
        (StatusCode::CONFLICT, &json!("platform_wide"))
    );
    for (header, expected) in [
        ("shard-9", StatusCode::NOT_FOUND),
        ("shard-3", StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let header = Some(("X-Universus-Shard", header));
        let (status, _) = site
            .call(&token, "GET", "/api/admin/users", header, None)
            .await;
        assert_eq!(status, expected);
    }
}

/// MCP-011: requests wait on the shard of whoever asked, and staff of every
/// shard may approve them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_of_assistants_are_counted_on_all_shards() {
    for with_dead_shard in [false, true] {
        let site = Site::open(with_dead_shard).await;
        let (_, token) = site.sign_in(0, "Boss", "superadmin").await;
        let (asker, _) = site.sign_in(1, "Asker", "superadmin").await;
        site.dbs[1]
            .client()
            .await
            .execute(
                "INSERT INTO mcp_approvals (universe_id, user_id, tool, permission, command_id,
                                            arguments)
                 VALUES (1, $1, 'ban_player', 'user:ban', 'command-1', '{}')",
                &[&asker],
            )
            .await
            .unwrap();
        let (status, body) = site
            .call(&token, "GET", "/api/admin/waiting", None, None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["mcpApprovals"], json!(1), "{body}");
        // With a silent shard nobody can say that there is no one else.
        let others = if with_dead_shard {
            Value::Null
        } else {
            json!(1)
        };
        assert_eq!(body["data"]["otherApprovers"], others, "{body}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rights_are_those_of_the_home_shard() {
    let site = Site::open(false).await;
    let (moderator, token) = site.sign_in(1, "Helper", "mod").await;
    let warn = format!("/api/admin/users/{SAME_NUMBER}/warn");
    let first = Some(("X-Universus-Shard", "shard-1"));
    let body = |name: &str| Some(command(name, json!({})));
    let (status, answer) = site.call(&token, "POST", &warn, first, body("warn1")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    // Not what the role does not hold.
    let (status, _) = site
        .call(&token, "GET", "/api/admin/shards", None, None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A grant that ends at home ends everywhere, and a role of the same number
    // on the other shard gives nothing.
    site.dbs[1]
        .client()
        .await
        .batch_execute(&format!(
            "SET app.staff_audited = 'yes';
             DELETE FROM staff_role_grants WHERE user_id = {moderator}"
        ))
        .await
        .unwrap();
    let (status, _) = site.call(&token, "POST", &warn, first, body("warn2")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let warned = "SELECT COUNT(*) FROM staff_audit_log WHERE action = 'player.warn'
                  AND result = 'done'";
    assert_eq!(site.number(0, warned).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn staff_drain_a_shard_and_move_a_universe() {
    let site = Site::open(false).await;
    let (_, token) = site.sign_in(0, "Boss", "superadmin").await;
    for shard in site.router.shards() {
        assert!(site.router.measure_shard(shard, &[]).await.unwrap());
    }
    let (status, body) = site
        .call(&token, "GET", "/api/admin/shards", None, None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let shards = body["data"]["shards"].as_array().unwrap();
    assert_eq!(shards.len(), 2);
    assert_eq!(shards[1]["universes"][0]["id"], json!(1_000_001));
    assert_eq!(shards[1]["answering"], json!(true));

    let drain = |name: &str, draining: bool| Some(command(name, json!({"draining": draining})));
    let path = "/api/admin/shards/shard-2/drain";
    let (status, body) = site
        .call(&token, "POST", path, None, drain("drain1", true))
        .await;
    assert_eq!(
        (status, &body["data"]["state"]),
        (StatusCode::OK, &json!("draining"))
    );
    // The page offers the servers that take a new universe, by name.
    let (_, body) = site
        .call(&token, "GET", "/api/admin/universes", None, None)
        .await;
    assert_eq!(
        body["data"]["servers"],
        json!([
            {"shardId": "shard-1", "takesNew": true},
            {"shardId": "shard-2", "takesNew": false}
        ]),
        "{body}"
    );
    let create = command(
        "create1",
        json!({"name": "New", "speed": 1, "registrationOpen": true}),
    );
    let (status, body) = site
        .call(&token, "POST", "/api/admin/universes", SECOND, Some(create))
        .await;
    assert_eq!(
        (status, &body["error"]),
        (StatusCode::CONFLICT, &json!("shard_draining"))
    );

    let order = |name: &str| {
        Some(command(
            name,
            json!({"universeId": 1, "targetShardId": "shard-2"}),
        ))
    };
    let moves = "/api/admin/shards/moves";
    let (status, body) = site
        .call(&token, "POST", moves, None, order("move01"))
        .await;
    assert_eq!(
        (status, &body["error"]),
        (StatusCode::CONFLICT, &json!("move_blocked"))
    );
    let (status, _) = site
        .call(&token, "POST", path, None, drain("drain2", false))
        .await;
    assert_eq!(status, StatusCode::OK);
    // The twin accounts are in the way, and the plan says so.
    let plan = "/api/admin/shards/move-plan?universeId=1&targetShardId=shard-2";
    let (_, body) = site.call(&token, "GET", plan, None, None).await;
    assert_eq!(
        body["data"]["blockers"][0]["code"],
        json!("numbers_taken"),
        "{body}"
    );
    site.dbs[1]
        .client()
        .await
        .batch_execute(&format!("DELETE FROM users WHERE id = {SAME_NUMBER}"))
        .await
        .unwrap();
    let (status, body) = site
        .call(&token, "POST", moves, None, order("move02"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let move_id = body["data"]["moveId"].as_i64().unwrap();
    let (_, body) = site
        .call(&token, "POST", moves, None, order("move03"))
        .await;
    assert_eq!(body["error"], json!("move_open"));

    let owners = [
        connection("shard-1", site.dbs[0].owner_url()),
        connection("shard-2", site.dbs[1].owner_url()),
    ];
    let mover = UniverseMover::new(site.router.clone(), &owners)
        .unwrap()
        .alone("test");
    mover.work().await.unwrap().unwrap();
    // The account of the person asking has moved as well, session and all.
    let one = format!("{moves}/{move_id}");
    let mut last = (StatusCode::OK, Value::Null);
    for _ in 0..100 {
        last = site.call(&token, "GET", &one, None, None).await;
        if last.0 == StatusCode::OK {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(last.0, StatusCode::OK, "{}", last.1);
    assert_eq!(last.1["data"]["phase"], json!("done"));
    assert!(!last.1["data"]["tables"].as_array().unwrap().is_empty());
    let cancel = Some(command("cancel1", json!({})));
    let (status, body) = site
        .call(&token, "POST", &format!("{one}/cancel"), None, cancel)
        .await;
    assert_eq!(
        (status, &body["error"]),
        (StatusCode::CONFLICT, &json!("move_past_return"))
    );
    let (_, body) = site
        .call(
            &token,
            "POST",
            "/api/admin/shards/shard-2/migrations/run",
            None,
            Some(command("migrate1", json!({}))),
        )
        .await;
    assert_eq!(body["error"], json!("nothing_pending"));
}
