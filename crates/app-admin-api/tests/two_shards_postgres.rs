//! One admin API for several shards (SHD-015): lists of all of them, changes on
//! the one that is named, and staff whose account is on another one.

#[path = "../../platform-db/tests/privacy_support/mod.rs"]
mod privacy_support;

use std::collections::{BTreeMap, BTreeSet};

use adapter_provider_payments::{Mode, Money, PaymentRecord, Provider};
use app_admin_api::auth::AdminPolicy;
use app_admin_api::routing::row_in;
use app_admin_api::state::AppState;
use app_admin_api::{build_router, route_policies};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use platform_db::{
    AuthSessionCreateInput, PrivacyRequestCreateInput, PrivacyRequestType, ShardConnection,
    ShardRouter, UniverseMover,
};
use platform_testkit::{TestDatabase, TestServer};
use privacy_support::fill_in_universe;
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
        (user_id, self.open_session(shard, user_id, name).await)
    }

    /// Once more after a new role, which ends older sessions.
    async fn open_session(&self, shard: usize, user_id: i32, secret: &str) -> String {
        let db = &self.dbs[shard];
        let issue = db
            .database()
            .create_auth_session(AuthSessionCreateInput {
                account_id: user_id.to_string(),
                session_id: platform_auth::generate_secure_id(),
                family_id: platform_auth::generate_secure_id(),
                refresh_token_digest: platform_auth::refresh_token_digest(secret).to_vec(),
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
        platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            "player",
            Some(issue.principal.universe_id),
            &issue.session_id,
            issue.principal.auth_epoch,
        )
        .unwrap()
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

    // Of a server that has never answered nobody knows the steps. Empty lists
    // would say that it has none, and that nothing is left to do.
    let steps = "/api/admin/shards/shard-2/migrations";
    let read = || site.call(&token, "GET", steps, None, None);
    let (_, body) = read().await;
    assert!(!body["data"]["applied"].as_array().unwrap().is_empty());
    assert_eq!(body["data"]["pending"], json!([]));
    site.dbs[0]
        .client()
        .await
        .batch_execute("UPDATE shard_status SET report = '{}' WHERE shard_id = 'shard-2'")
        .await
        .unwrap();
    let (_, body) = read().await;
    assert_eq!(body["data"]["applied"], Value::Null, "{body}");
    assert_eq!(body["data"]["pending"], Value::Null, "{body}");
}

/// Whatever the answer to "cancel" says is what happens, at every moment of a
/// move. "Too late" is an answer; a yes to a move that goes on is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_move_does_not_happen_and_a_late_cancel_is_refused() {
    let site = Site::open(false).await;
    let (boss, _) = site.sign_in(0, "Boss", "superadmin").await;
    let first = site.dbs[0].client().await;
    let universe: i64 = first
        .query_one(
            "INSERT INTO universes (name, speed) VALUES ('Mover', 1) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    first
        .execute(
            "INSERT INTO users (username, email, password_hash, universe_id)
             SELECT 'mover' || n, 'mover' || n || '@example.test', 'x', $1
             FROM generate_series(1, 3) AS n",
            &[&universe],
        )
        .await
        .unwrap();
    let keeper = ShardRouter::connect(
        Some(&site.dbs[0].connection_url()),
        &[
            connection("shard-1", site.dbs[0].connection_url()),
            connection("shard-2", site.dbs[1].connection_url()),
        ],
        vec![7; 32],
    )
    .unwrap();
    keeper.start().await.unwrap();
    for shard in keeper.shards() {
        keeper.maintain_shard(shard).await.unwrap();
    }
    let mover = |holder: &str| {
        UniverseMover::new(
            site.router.clone(),
            &[
                connection("shard-1", site.dbs[0].owner_url()),
                connection("shard-2", site.dbs[1].owner_url()),
            ],
        )
        .unwrap()
        .alone(holder)
    };
    for (n, (place, in_time)) in [
        ("copying", true),
        ("closed", true),
        ("compared", true),
        ("arrived but not committed", false),
        ("committed", false),
    ]
    .into_iter()
    .enumerate()
    {
        // A sign-in is fresh for five minutes, and all moves take longer.
        let token = site.open_session(0, boss, &format!("Boss {n}")).await;
        let here: String = first
            .query_one(
                "SELECT shard_id FROM directory_universes WHERE universe_id = $1",
                &[&universe],
            )
            .await
            .unwrap()
            .get(0);
        let there = if here == "shard-1" {
            "shard-2"
        } else {
            "shard-1"
        };
        let (status, body) = site
            .call(
                &token,
                "POST",
                "/api/admin/shards/moves",
                None,
                Some(command(
                    &format!("order-{n}"),
                    json!({"universeId": universe, "targetShardId": there}),
                )),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{place}: {body}");
        let one = format!(
            "/api/admin/shards/moves/{}",
            body["data"]["moveId"].as_i64().unwrap()
        );
        mover("cut off")
            .work_until(Some(std::sync::Arc::new(move |now| now == place)))
            .await
            .unwrap_err();
        let (status, body) = site
            .call(
                &token,
                "POST",
                &format!("{one}/cancel"),
                None,
                Some(command(&format!("cancel-{n}"), json!({}))),
            )
            .await;
        if in_time {
            assert_eq!(status, StatusCode::OK, "{place}: {body}");
        } else {
            assert_eq!(
                (status, &body["error"]),
                (StatusCode::CONFLICT, &json!("move_past_return")),
                "{place}"
            );
        }
        first
            .execute("UPDATE service_leases SET expires_at = now()", &[])
            .await
            .unwrap();
        let next = mover("next");
        while next.work().await.is_err() {}
        let (_, body) = site.call(&token, "GET", &one, None, None).await;
        let (phase, at) = if in_time {
            ("cancelled", &here[..])
        } else {
            ("done", there)
        };
        assert_eq!(body["data"]["phase"], json!(phase), "{place}: {body}");
        let shard = usize::from(at == "shard-2");
        assert_eq!(
            site.number(
                shard,
                &format!("SELECT COUNT(*) FROM users WHERE universe_id = {universe}")
            )
            .await,
            3,
            "{place}"
        );
        assert_eq!(
            site.number(
                shard,
                &format!(
                    "SELECT (state <> 'maintenance')::INT::BIGINT FROM universes
                     WHERE id = {universe}"
                )
            )
            .await,
            1,
            "{place}: the players are let in again"
        );
    }
}

/// The service does not keep the directory. Before, staff were told that their
/// new universe does not exist, until the sharding worker had entered it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_universe_can_be_opened_at_once() {
    let site = Site::open(false).await;
    let (_, token) = site.sign_in(0, "Maker", "superadmin").await;
    let create = command(
        "create1",
        json!({"name": "Fresh", "speed": 1, "registrationOpen": true}),
    );
    let (status, made) = site
        .call(&token, "POST", "/api/admin/universes", SECOND, Some(create))
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let path = format!(
        "/api/admin/universes/{}",
        made["data"]["createdUniverseId"].as_i64().unwrap()
    );
    let open = command("open1", json!({"change": "state", "state": "online"}));
    let (status, opened) = site.call(&token, "PATCH", &path, None, Some(open)).await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    let online = "SELECT COUNT(*) FROM universes WHERE name = 'Fresh' AND state = 'online'";
    assert_eq!(site.number(1, online).await, 1);
}

/// Asks every route of the service about something that only the second shard
/// has, without saying where it is. A new route that forgets that there are
/// several databases appears in one of the lists here.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_route_finds_what_is_on_the_second_shard() {
    let site = Site::open(false).await;
    let (_, token) = site.sign_in(0, "Boss", "superadmin").await;
    let there = site.dbs[1].client().await;
    let people: Vec<i32> = there
        .query(
            "INSERT INTO users (username, email, password_hash, universe_id)
             SELECT 'there' || n, 'there' || n || '@example.test', '!test!', $1
             FROM generate_series(1, 3) AS n RETURNING id",
            &[&UNIVERSES[1]],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let policies: Vec<_> = route_policies()
        .into_iter()
        .filter(|route| {
            // About whoever asks. The others are on no shard.
            route.policy != AdminPolicy::Public && !route.path.starts_with("/api/admin/session")
        })
        .collect();
    let plain = |path: &str| {
        path.split('/')
            .map(|part| match part {
                ":kind" => "construction_queue",
                part if part.starts_with(':') => "1",
                part => part,
            })
            .collect::<Vec<_>>()
            .join("/")
    };
    let tables: BTreeSet<String> = policies
        .iter()
        .filter_map(|route| row_in(&plain(route.path)))
        .map(|(what, _)| what.table().to_string())
        .chain(["research_queue", "shipyard_queue"].map(str::to_string))
        .collect();
    let mut wanted: Vec<String> = tables.iter().cloned().collect();
    wanted.retain(|table| table != "users");
    let faults = fill_in_universe(
        &there,
        UNIVERSES[1],
        people[1],
        people[2],
        1_900_000,
        &wanted,
    )
    .await;
    assert_eq!(faults, Vec::<String>::new());
    // The columns are filled with anything of their type. This one is read.
    let paid = PaymentRecord::new(
        Provider::Stripe,
        Mode::Test,
        "u2-000000000000000000000001".parse().unwrap(),
        Money::new(299, "USD".parse().unwrap()).unwrap(),
    );
    there
        .execute(
            "UPDATE payment_orders SET record = $1::TEXT::JSONB",
            &[&serde_json::to_string(&paid).unwrap()],
        )
        .await
        .unwrap();
    let mut numbers = BTreeMap::from([("users".to_string(), i64::from(people[1]))]);
    for table in &wanted {
        let highest = format!("SELECT MAX(id)::BIGINT FROM {table}");
        numbers.insert(table.clone(), site.number(1, &highest).await);
    }

    let (mut needs_a_name, mut not_found, mut first_only) = (Vec::new(), Vec::new(), Vec::new());
    let mut broken = Vec::new();
    for route in &policies {
        let label = format!("{} {}", route.method, route.path);
        let example = plain(route.path);
        let row = row_in(&example).map(|(what, _)| numbers[what.table()]);
        let of_a_universe = [":universe_id", "/universes/:id"]
            .iter()
            .any(|name| route.path.contains(name));
        let number = row.or(of_a_universe.then_some(UNIVERSES[1]));
        let path = match number {
            Some(number) => example.replacen("/1", &format!("/{number}"), 1),
            None => example,
        };
        let body = (route.method != "GET").then(|| json!({}));
        let (status, answer) = site
            .call(&token, route.method, &path, None, body.clone())
            .await;
        let error = answer["error"].as_str().unwrap_or_default().to_string();
        // A second opinion needs a provider, which this service has not.
        if status.is_server_error()
            && !["opinions_off", "not_implemented"].contains(&error.as_str())
        {
            broken.push(format!("{label}: {status} {answer}"));
        }
        assert_ne!(error, "shard_ambiguous", "{label}");
        if error == "shard_required" {
            needs_a_name.push(label.clone());
            let (status, answer) = site.call(&token, route.method, &path, SECOND, body).await;
            let error = answer["error"].as_str().unwrap_or_default();
            if status.is_server_error() || error.starts_with("shard_") {
                broken.push(format!("{label} on the second: {status} {answer}"));
            }
        } else if status == StatusCode::NOT_FOUND {
            not_found.push(label);
        } else if route.method == "GET"
            && status == StatusCode::OK
            && number.is_none()
            && !answer.to_string().contains("shard-2")
        {
            first_only.push(label);
        }
    }
    println!("name: {needs_a_name:#?}\nnot found: {not_found:#?}\nfirst: {first_only:#?}");
    assert_eq!(broken, Vec::<String>::new());
    assert_eq!(needs_a_name, NEEDS_A_NAME);
    assert_eq!(not_found, COMMON_NUMBERS);
    assert_eq!(first_only, THE_SAME_EVERYWHERE);
}

/// Pages name the shard with these: nothing in the address tells it.
/// A hold has its number and its kind, so the number alone does not say it.
const NEEDS_A_NAME: &[&str] = &[
    "GET /api/admin/audit/export",
    "POST /api/admin/bots",
    "POST /api/admin/bots/pause",
    "POST /api/admin/bots/remove",
    "POST /api/admin/maintenance/start",
    "POST /api/admin/maintenance/stop",
    "GET /api/admin/mcp/approvals/:id",
    "POST /api/admin/mcp/approvals/:id/approve",
    "POST /api/admin/mcp/approvals/:id/refuse",
    "POST /api/admin/bulk/block",
    "POST /api/admin/bulk/warn",
    "POST /api/admin/privacy/retention/run",
    "GET /api/admin/privacy/retention/settings",
    "PUT /api/admin/privacy/retention/settings",
    "GET /api/admin/privacy/retention/categories",
    "PUT /api/admin/privacy/retention/categories/:category",
    "POST /api/admin/privacy/retention/approval",
    "POST /api/admin/privacy/holds",
    "POST /api/admin/privacy/holds/:id/release",
    "POST /api/admin/privacy/holds/:id/review",
    "GET /api/admin/privacy/bot-removals",
    "POST /api/admin/privacy/bot-removals/approval",
    "POST /api/admin/universes",
];
/// Numbers of common tables and names of shards, which this test has not. The
/// case is not one of the rules against cheating, and the player is no bot.
const COMMON_NUMBERS: &[&str] = &[
    "GET /api/admin/ads/images/:id",
    "GET /api/admin/anticheat/rules/:key/history",
    "GET /api/admin/anticheat/cases/:id",
    "GET /api/admin/bots/:id/turns",
    "GET /api/admin/mcp/requests/:id",
    "DELETE /api/admin/mcp/tokens/:id",
    "GET /api/admin/shards/moves/:move_id",
    "POST /api/admin/shards/:shard_id/drain",
    "GET /api/admin/shards/:shard_id/migrations",
    "POST /api/admin/shards/:shard_id/migrations/run",
];
/// Common tables, sums over all shards, what one's own assistant has asked for,
/// and lists that are empty in this test.
const THE_SAME_EVERYWHERE: &[&str] = &[
    "GET /api/admin/achievements",
    "GET /api/admin/ads",
    "GET /api/admin/ads/counts",
    "GET /api/admin/ads/consent",
    "GET /api/admin/anticheat/rules",
    "GET /api/admin/anticheat/cases",
    "GET /api/admin/anticheat/trials",
    "GET /api/admin/revision",
    "GET /api/admin/security/settings",
    "GET /api/admin/bots",
    "GET /api/admin/settings",
    "GET /api/admin/settings/history",
    "GET /api/admin/dashboard",
    "GET /api/admin/waiting",
    "GET /api/admin/analytics",
    "GET /api/admin/status",
    "GET /api/admin/deliveries/dead",
    "GET /api/admin/mcp/approvals",
    "GET /api/admin/mcp/requests",
    "GET /api/admin/mcp/policy",
    "GET /api/admin/mcp/policy/versions",
    "GET /api/admin/mcp/policy/versions/:version",
    "GET /api/admin/mcp/calls",
    "GET /api/admin/mcp/tokens",
    "GET /api/admin/payments/settings",
    "GET /api/admin/communications",
    "GET /api/admin/communications/sms",
    "GET /api/admin/sign-in-providers",
    "GET /api/admin/settings/old-secrets",
    "GET /api/admin/fleets/stuck",
    "GET /api/admin/orders/failed",
    "GET /api/admin/privacy/holds",
    "GET /api/admin/promotions",
    "GET /api/admin/permissions",
    "GET /api/admin/roles",
    "GET /api/admin/staff",
];

fn reasoned(mut body: Value) -> Option<Value> {
    body["reason"] = json!("test");
    Some(body)
}

/// Roles and codes for accounts of any shard, and roles for universes of any.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn roles_and_codes_are_given_and_taken_on_every_shard() {
    let site = Site::open(false).await;
    let (_, boss) = site.sign_in(0, "Boss", "superadmin").await;
    // One is on the second shard, and the other works there from the first.
    let (theirs, _) = site.sign_in(1, "Theirs", "support").await;
    let (ours, helper) = site.sign_in(0, "Ours", "support").await;
    let role = site
        .number(0, "SELECT id::BIGINT FROM roles WHERE name = 'super_mod'")
        .await;
    for (shard, person) in [(1, theirs), (0, ours)] {
        let roles = format!("/api/admin/staff/{person}/roles");
        let grant = reasoned(json!({"roleId": role, "universeId": UNIVERSES[1]}));
        let (status, answer) = site.call(&boss, "POST", &roles, None, grant).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let held = format!(
            "SELECT COUNT(*) FROM staff_role_grants
             WHERE user_id = {person} AND universe_id = {}",
            UNIVERSES[1]
        );
        assert_eq!(site.number(shard, &held).await, 1);
        assert_eq!(site.number(1 - shard, &held).await, 0);

        let code = format!("/api/admin/staff/{person}/activation-code");
        let (status, answer) = site
            .call(&boss, "POST", &code, None, reasoned(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(answer["data"]["code"].is_string(), "{answer}");
    }
    let unknown = reasoned(json!({"roleId": role, "universeId": 77}));
    let path = format!("/api/admin/staff/{theirs}/roles");
    let (status, answer) = site.call(&boss, "POST", &path, None, unknown).await;
    assert!(status.is_client_error(), "no such universe: {answer}");

    // The new right is good on the other shard and not at home.
    let mute = |name: &str| Some(command(name, json!({"endsAtUnix": null})));
    let path = format!("/api/admin/users/{SAME_NUMBER}/mute");
    let (status, answer) = site
        .call(&helper, "POST", &path, SECOND, mute("mute1"))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let first = Some(("X-Universus-Shard", "shard-1"));
    let (status, answer) = site
        .call(&helper, "POST", &path, first, mute("mute2"))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");

    // The list says where each person is, and each grant can be taken.
    let (_, list) = site
        .call(&boss, "GET", "/api/admin/staff", None, None)
        .await;
    let shown = list.to_string();
    assert!(
        shown.contains("Theirs") && shown.contains("shard-2"),
        "{list}"
    );
    for (shard, person) in [(1, theirs), (0, ours)] {
        let grant = site
            .number(
                shard,
                &format!(
                    "SELECT id::BIGINT FROM staff_role_grants
                     WHERE user_id = {person} AND universe_id IS NOT NULL"
                ),
            )
            .await;
        let path = format!("/api/admin/staff/{person}/roles/{grant}");
        let (status, answer) = site
            .call(&boss, "DELETE", &path, None, reasoned(json!({})))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let left = format!(
            "SELECT COUNT(*) FROM staff_role_grants
             WHERE user_id = {person} AND universe_id IS NOT NULL"
        );
        assert_eq!(site.number(shard, &left).await, 0);
    }
}

/// `staff superadmin NAME`, for an account of any shard.
/// Staff look at the game of a player on another shard. The view lasts as long as
/// their session and their right, which are both on their own shard.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_view_of_a_player_on_another_shard_ends_with_the_session_at_home() {
    let site = Site::open(false).await;
    let database = site.dbs[1].database();
    for (index, end) in [
        "",
        "DELETE FROM staff_sessions",
        "DELETE FROM staff_role_grants WHERE user_id = ",
    ]
    .into_iter()
    .enumerate()
    {
        // Somebody has to stay superadmin.
        site.sign_in(0, &format!("Keeper{index}"), "superadmin")
            .await;
        let (staff_id, token) = site
            .sign_in(0, &format!("Looker{index}"), "superadmin")
            .await;
        let path = format!("/api/admin/users/{SAME_NUMBER}/view");
        let body = json!({"commandId": format!("view-of-another-{index}"), "reason": "test"});
        let shard = Some(("x-universus-shard", "shard-2"));
        let (status, started) = site.call(&token, "POST", &path, shard, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{started}");
        let code = started["data"]["code"].as_str().unwrap();
        let shards = Some(&site.router);
        // Without the shards nobody can say whether the session lives.
        let view = database
            .open_staff_view(code, shards)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (view.user_id, view.universe_id),
            (SAME_NUMBER, UNIVERSES[1])
        );
        let person = SAME_NUMBER.to_string();
        let live = || database.live_staff_view(&person, Some(UNIVERSES[1]), &view.view_id, shards);
        assert!(live().await.unwrap().is_some());
        assert!(database
            .live_staff_view(&person, Some(UNIVERSES[1]), &view.view_id, None)
            .await
            .is_err());
        if end.is_empty() {
            assert!(database
                .end_staff_view(&view.view_id, None, shards)
                .await
                .unwrap());
        } else {
            let end = match end.ends_with("= ") {
                true => format!("{end}{staff_id}"),
                false => end.to_string(),
            };
            site.dbs[0]
                .client()
                .await
                .batch_execute(&end)
                .await
                .unwrap();
        }
        assert!(live().await.unwrap().is_none(), "{end}");
        site.dbs[1]
            .client()
            .await
            .batch_execute("UPDATE staff_views SET ended_at = now() WHERE ended_at IS NULL")
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_command_on_the_server_finds_an_account_on_any_shard() {
    let site = Site::open(false).await;
    for (shard, name) in ["Uno", "Dos"].into_iter().enumerate() {
        site.dbs[shard]
            .client()
            .await
            .execute(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 VALUES ($1::TEXT, $1::TEXT || '@example.test', '!test!', $2)",
                &[&name, &UNIVERSES[shard]],
            )
            .await
            .unwrap();
        let place = site.router.host_database_of(name).await.unwrap();
        place.host_make_superadmin(name).await.unwrap();
        let held = format!(
            "SELECT COUNT(*) FROM staff_role_grants JOIN users ON users.id = user_id
             WHERE username = '{name}'"
        );
        assert_eq!(site.number(shard, &held).await, 1);
        assert_eq!(site.number(1 - shard, &held).await, 0);
    }
    assert!(site.router.host_database_of("Nobody").await.is_err());
    // The same number twice names nobody.
    let twin = format!("id:{SAME_NUMBER}");
    assert!(site.router.host_database_of(&twin).await.is_err());
}

/// Bots are removed on the server they live on. A number of another server is
/// refused, although a bot has the same one here.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bot_removals_are_approved_on_the_server_of_the_bots() {
    let site = Site::open(false).await;
    let (_, officer) = site.sign_in(0, "Paula", "privacy_officer").await;
    let (limited, _) = site.sign_in(0, "Pedro", "mod").await;
    let (_, moderator) = site.sign_in(0, "Mod", "super_mod").await;
    let mut requests = Vec::new();
    for (db, universe_id) in site.dbs.iter().zip(UNIVERSES) {
        db.client()
            .await
            .batch_execute(&format!(
                "INSERT INTO users (id, username, email, password_hash, universe_id, is_bot)
                 VALUES (5100, 'Bot{universe_id} [BOT]', 'bot{universe_id}@example.test', '!test!',
                         {universe_id}, TRUE);
                 SELECT setval(pg_get_serial_sequence('gdpr_requests', 'id'), 7000)"
            ))
            .await
            .unwrap();
        requests.push(
            db.database()
                .create_privacy_request(PrivacyRequestCreateInput {
                    universe_id,
                    user_id: 5100,
                    request_type: PrivacyRequestType::Erasure,
                    idempotency_key: "removal".to_string(),
                    request_source: "bot_removal".to_string(),
                    requester_ip_digest: None,
                    encrypted_payload: None,
                    erasure_cooling_off_seconds: Some(0),
                })
                .await
                .unwrap(),
        );
    }
    assert_eq!(requests[0].id, requests[1].id, "the same number on both");
    // Somebody with the right for the first universe alone.
    site.dbs[0]
        .client()
        .await
        .execute(
            "INSERT INTO staff_role_grants (user_id, role_id, universe_id, reason)
             SELECT $1, id, 1, 'test' FROM roles WHERE name = 'privacy_officer'",
            &[&limited],
        )
        .await
        .unwrap();
    let elsewhere = site.open_session(0, limited, "Pedro again").await;

    let list = "/api/admin/privacy/bot-removals";
    let approve = "/api/admin/privacy/bot-removals/approval";
    let first: Option<(&str, &str)> = Some(("X-Universus-Shard", "shard-1"));
    let decided = || async {
        let count = "SELECT COUNT(*) FROM privacy_admin_decisions";
        (site.number(0, count).await, site.number(1, count).await)
    };
    let body = |shard: &str| {
        Some(json!({"reasonCode": "bots_not_needed", "requests": [
            {"shardId": shard, "id": requests[1].id, "version": requests[1].version}]}))
    };
    let (status, answer) = site.call(&officer, "GET", list, None, None).await;
    assert_eq!(
        (status, &answer["error"]),
        (StatusCode::CONFLICT, &json!("shard_required"))
    );
    let (status, _) = site.call(&moderator, "GET", list, SECOND, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (header, shard, name) in [
        (first, "shard-1", "Bot1 [BOT]"),
        (SECOND, "shard-2", "Bot1000001 [BOT]"),
    ] {
        let (status, answer) = site.call(&officer, "GET", list, header, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["data"]["total"], 1, "{answer}");
        let row = &answer["data"]["removals"][0];
        assert_eq!(
            (&row["shardId"], &row["username"]),
            (&json!(shard), &json!(name))
        );
    }

    // Shown on one server, sent to another one: refused, and nothing happened.
    for (header, shown_on) in [(SECOND, "shard-1"), (first, "shard-2")] {
        let (status, answer) = site
            .call(&officer, "POST", approve, header, body(shown_on))
            .await;
        assert_eq!(
            (status, &answer["code"]),
            (StatusCode::CONFLICT, &json!("privacy_request_elsewhere")),
            "{answer}"
        );
    }
    // A right for the first universe says nothing about the second one.
    let (status, answer) = site.call(&elsewhere, "GET", list, SECOND, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["total"], 0, "{answer}");
    let (status, answer) = site
        .call(&elsewhere, "POST", approve, SECOND, body("shard-2"))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["approved"], json!([]), "{answer}");
    assert_eq!(decided().await, (0, 0));

    let (status, answer) = site
        .call(&officer, "POST", approve, SECOND, body("shard-2"))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["approved"], json!([requests[1].id]));
    assert_eq!(decided().await, (0, 1), "only on the second server");
    let (_, answer) = site.call(&officer, "GET", list, SECOND, None).await;
    assert_eq!(answer["data"]["total"], 0, "{answer}");
    let (_, answer) = site.call(&officer, "GET", list, first, None).await;
    assert_eq!(answer["data"]["total"], 1, "{answer}");
}

/// ANA-003 over several servers: a withheld part withholds the sum, and a
/// server that does not answer is named.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn statistics_are_those_of_one_server_or_of_all() {
    let site = Site::open(true).await;
    let (_, boss) = site.sign_in(0, "Boss", "superadmin").await;
    let (_, moderator) = site.sign_in(0, "Mod", "mod").await;
    for (db, (universe, people)) in site.dbs.iter().zip([(UNIVERSES[0], 6), (UNIVERSES[1], 5)]) {
        db.client()
            .await
            .batch_execute(&format!(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 SELECT 'guest' || n || 'of{universe}', 'guest' || n || 'of{universe}@example.test',
                        '!test!', {universe} FROM generate_series(1, {people}) AS n;
                 INSERT INTO analytics_events
                     (event_id, user_id, event_type, event_properties, created_at)
                 SELECT gen_random_uuid(), id, 'feature_used',
                        '{{\"feature\": \"galaxy\"}}'::JSONB, now()
                 FROM users WHERE username LIKE 'guest%'"
            ))
            .await
            .unwrap();
    }
    let path = "/api/admin/analytics?days=1";
    let first: Option<(&str, &str)> = Some(("X-Universus-Shard", "shard-1"));
    let (status, _) = site.call(&moderator, "GET", path, None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Active today, uses of the galaxy, new accounts, and who is missing.
    let read = |header: Option<(&'static str, &'static str)>| {
        let (site, boss) = (&site, &boss);
        async move {
            let (status, answer) = site.call(boss, "GET", path, header, None).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let data = &answer["data"];
            assert_eq!(data["smallestGroup"], 5, "no sum");
            assert_eq!(data["featureDays"], 30, "no sum");
            json!([
                data["days"][0]["active"],
                data["months"][5]["active"],
                data["features"][0]["uses"],
                data["days"][0]["registrations"],
                data["unavailableShards"],
            ])
        }
    };
    // Not the entry that a visit of the staff leaves on the second server.
    let players = "SELECT COUNT(*) FROM users WHERE universe_id > 0";
    let new = [site.number(0, players).await, site.number(1, players).await];
    assert_eq!(read(first).await, json!([6, 6, 6, new[0], null]));
    assert_eq!(read(SECOND).await, json!([5, 5, 5, new[1], null]));
    let all = new[0] + new[1];
    assert_eq!(read(None).await, json!([11, 11, 11, all, ["shard-3"]]));
    // Nor is it in the list of the players, or somebody who can be given to.
    let visitors = "SELECT COUNT(*) FROM users WHERE universe_id = 0";
    assert!(site.number(1, visitors).await > 0);
    let boss_id = site
        .number(0, "SELECT id::BIGINT FROM users WHERE username = 'Boss'")
        .await;
    let (status, answer) = site
        .call(&boss, "GET", "/api/admin/users?search=Boss", None, None)
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let rows = answer["data"]["players"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{answer}");
    assert_eq!(rows[0]["id"], boss_id);
    let there = site.dbs[1].database();
    let boss_id = i32::try_from(boss_id).unwrap();
    assert!(there.player_universe(boss_id).await.is_err());

    // One less, and the second server withholds its part. The sum may be
    // neither 6 nor 10: the one is not all, and the other gives the 4 away.
    site.dbs[1]
        .client()
        .await
        .batch_execute(
            "DELETE FROM analytics_events WHERE pseudonym = (
                SELECT pseudonym FROM analytics_pseudonyms ORDER BY user_id DESC LIMIT 1)",
        )
        .await
        .unwrap();
    assert_eq!(read(first).await, json!([6, 6, 6, new[0], null]));
    assert_eq!(read(SECOND).await, json!([null, null, null, new[1], null]));
    assert_eq!(
        read(None).await,
        json!([null, null, null, all, ["shard-3"]])
    );
    // That server cannot be chosen alone.
    let third = Some(("X-Universus-Shard", "shard-3"));
    let (status, answer) = site.call(&boss, "GET", path, third, None).await;
    assert_eq!(
        (status, &answer["error"]),
        (StatusCode::SERVICE_UNAVAILABLE, &json!("shard_unavailable"))
    );
}

/// Whoever has the right decides on requests of every universe, without an
/// account there. It still takes two people, and nobody decides on their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn privacy_requests_are_decided_from_another_shard_by_two_people() {
    let site = Site::open(false).await;
    let (_, first) = site.sign_in(0, "Paula", "privacy_officer").await;
    let (_, second) = site.sign_in(0, "Pedro", "privacy_officer").await;
    let (_, moderator) = site.sign_in(0, "Mod", "super_mod").await;
    let (officer, own) = site.sign_in(1, "Petra", "privacy_officer").await;
    let mut requests = Vec::new();
    for (user_id, key) in [(SAME_NUMBER, "erasure-one"), (officer, "erasure-two")] {
        requests.push(
            site.dbs[1]
                .database()
                .create_privacy_request(PrivacyRequestCreateInput {
                    universe_id: UNIVERSES[1],
                    user_id,
                    request_type: PrivacyRequestType::Erasure,
                    idempotency_key: key.to_string(),
                    request_source: "two_shards".to_string(),
                    requester_ip_digest: None,
                    encrypted_payload: None,
                    erasure_cooling_off_seconds: Some(0),
                })
                .await
                .unwrap(),
        );
    }
    let (status, list) = site
        .call(&first, "GET", "/api/admin/privacy/requests", None, None)
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let listed = list["data"]["requests"].as_array().unwrap();
    assert_eq!(listed.len(), 2, "{list}");
    assert!(listed.iter().all(|row| row["shardId"] == "shard-2"));

    let one = format!("/api/admin/privacy/requests/{}", requests[0].id);
    let decide = format!("{one}/decisions");
    let approve = |version: i64| {
        Some(
            json!({"decision": "approve", "reasonCode": "verified_subject_request",
                    "expectedVersion": version}),
        )
    };
    let (status, _) = site.call(&moderator, "GET", &one, None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, answer) = site.call(&first, "GET", &one, None, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let version = requests[0].version;
    let (status, answer) = site
        .call(&first, "POST", &decide, None, approve(version))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["status"], json!("in_review"));
    let version = answer["data"]["version"].as_i64().unwrap();
    // The same person is no second one.
    let (status, answer) = site
        .call(&first, "POST", &decide, None, approve(version))
        .await;
    assert_ne!(answer["data"]["status"], json!("queued"), "{status}");
    let state = format!(
        "SELECT (status = 'in_review')::INT::BIGINT FROM gdpr_requests WHERE id = {}",
        requests[0].id
    );
    assert_eq!(site.number(1, &state).await, 1);
    let (_, now) = site.call(&second, "GET", &one, None, None).await;
    let version = now["data"]["request"]["version"]
        .as_i64()
        .unwrap_or_else(|| panic!("{now}"));
    let (status, answer) = site
        .call(&second, "POST", &decide, None, approve(version))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["status"], json!("queued"), "{answer}");

    // Nobody decides on their own request, wherever it is.
    let decide = format!("/api/admin/privacy/requests/{}/decisions", requests[1].id);
    let (status, answer) = site
        .call(&own, "POST", &decide, None, approve(requests[1].version))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    let untouched = format!(
        "SELECT COUNT(*) FROM privacy_admin_decisions WHERE request_id = {}",
        requests[1].id
    );
    assert_eq!(site.number(1, &untouched).await, 0);
}
