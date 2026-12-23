//! What an assistant of the staff changes on another shard than that of its
//! owner (MCP-011, SHD-015): once, with the rights of both people, and never
//! reported as done when it is not.

mod support;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use app_admin_api::mcp_changes::finish_left_behind;
use app_admin_api::state::AppState;
use app_api_gateway::accounts::AccountRepository;
use axum::body::Body;
use axum::http::Request;
use axum::Router;
use platform_auth::Permission;
use platform_db::{
    ShardConnection, ShardRouter, StaffActor, StaffChange, StaffRequest, StaffScope, UniverseMover,
};
use platform_testkit::{TestDatabase, TestServer};
use serde_json::{json, Value};
use support::signed_in::{sign_in, Actor};
use support::{call_tool, connect, data, everything, set_policy, staff_token, Client, Servers};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tower::ServiceExt;

/// The way to the second shard, which can be cut.
struct Line {
    address: SocketAddr,
    open: watch::Sender<bool>,
}

impl Line {
    async fn to(server: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (open, is_open) = watch::channel(true);
        tokio::spawn(async move {
            while let Ok((mut near, _)) = listener.accept().await {
                let mut is_open = is_open.clone();
                tokio::spawn(async move {
                    if !*is_open.borrow() {
                        return;
                    }
                    let Ok(mut far) = TcpStream::connect(server).await else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                        _ = async {
                            while *is_open.borrow_and_update() {
                                if is_open.changed().await.is_err() {
                                    break;
                                }
                            }
                        } => {}
                    }
                });
            }
        });
        Self { address, open }
    }

    fn cut(&self) {
        self.open.send(false).unwrap();
    }

    fn mend(&self) {
        self.open.send(true).unwrap();
    }
}

struct Pair {
    dbs: [TestDatabase; 2],
    line: Line,
    router: ShardRouter,
    state: AppState,
    admin: Router,
    servers: Servers,
    /// Staff of each shard: the one who asks, and the one who approves.
    askers: [Actor; 2],
    bosses: [Actor; 2],
    players: [Actor; 2],
    commands: AtomicU32,
}

const SHARDS: [&str; 2] = ["shard-1", "shard-2"];
const SUSPENSIONS: &str = "SELECT COUNT(*) FROM account_suspensions";

fn connection(index: usize, database_url: String) -> ShardConnection {
    ShardConnection {
        shard_id: SHARDS[index].to_string(),
        database_url,
    }
}

impl Pair {
    async fn open() -> Self {
        let dbs = [
            TestDatabase::create().await,
            TestServer::start().await.create_database().await,
        ];
        // Roles are the same on every shard, with the same numbers.
        for db in &dbs {
            db.client()
                .await
                .batch_execute(
                    "INSERT INTO roles (name, description, protected)
                     VALUES ('mcp_user', 'test', FALSE)",
                )
                .await
                .unwrap();
        }
        let direct = dbs[1].connection_url();
        let (before, rest) = direct.split_once('@').unwrap();
        let (server, after) = rest.split_once('/').unwrap();
        let server = tokio::net::lookup_host(server).await.unwrap().next();
        let line = Line::to(server.unwrap()).await;
        let router = ShardRouter::connect(
            Some(&dbs[0].connection_url()),
            &[
                connection(0, dbs[0].connection_url()),
                connection(1, format!("{before}@{}/{after}", line.address)),
            ],
            vec![7; 32],
        )
        .unwrap();
        router.start().await.unwrap();
        for shard in router.shards() {
            router.maintain_shard(shard).await.unwrap();
        }
        dbs[1]
            .client()
            .await
            .batch_execute("ALTER SEQUENCE users_id_seq RESTART WITH 900001")
            .await
            .unwrap();
        let askers = [
            sign_in(&dbs[0], "Asker1", "superadmin").await,
            sign_in(&dbs[1], "Asker2", "superadmin").await,
        ];
        let bosses = [
            sign_in(&dbs[0], "Boss1", "superadmin").await,
            sign_in(&dbs[1], "Boss2", "superadmin").await,
        ];
        let players = [
            sign_in(&dbs[0], "Player1", "player").await,
            sign_in(&dbs[1], "Player2", "player").await,
        ];
        set_policy(&dbs[0], &everything()).await;
        let state = AppState::sharded(router.clone());
        Self {
            admin: app_admin_api::build_router(state.clone()),
            servers: Servers::start(
                dbs[0].database(),
                AccountRepository::sharded(router.clone()),
            )
            .await,
            dbs,
            line,
            router,
            state,
            askers,
            bosses,
            players,
            commands: AtomicU32::new(0),
        }
    }

    async fn run(&self, shard: usize, statement: &str) {
        let client = self.dbs[shard].client().await;
        client.batch_execute(statement).await.expect(statement);
    }

    async fn count(&self, shard: usize, query: &str) -> i64 {
        let client = self.dbs[shard].client().await;
        client.query_one(query, &[]).await.expect(query).get(0)
    }

    async fn client(&self, shard: usize) -> Client {
        self.client_of(shard, &self.askers[shard]).await
    }

    async fn client_of(&self, shard: usize, asker: &Actor) -> Client {
        let token = staff_token(&self.dbs[shard], asker).await;
        connect(&self.servers.staff, &token).await
    }

    fn command(&self, mut arguments: Value) -> Value {
        let number = self.commands.fetch_add(1, Ordering::Relaxed);
        arguments["commandId"] = json!(format!("change-{number:04}"));
        arguments["reason"] = json!("Because");
        arguments
    }

    fn ban(&self, player: &Actor) -> Value {
        self.command(json!({"userId": player.id, "endsAtUnix": null}))
    }

    async fn ask(&self, client: &Client, tool: &str, arguments: Value) -> i64 {
        let waiting = data(client, tool, arguments).await;
        assert_eq!(waiting["status"], "waiting", "{waiting}");
        waiting["approvalId"].as_i64().unwrap()
    }

    /// The error of a call that must not be carried out.
    async fn no(&self, client: &Client, tool: &str, arguments: Value) -> String {
        let answer = call_tool(client, tool, arguments).await.unwrap();
        let told = answer.structured_content.unwrap_or_default();
        assert_eq!(answer.is_error, Some(true), "{tool}: {told}");
        told["data"]["answer"]["error"]["untrustedText"]
            .as_str()
            .unwrap_or_else(|| panic!("{told}"))
            .to_string()
    }

    async fn site(
        &self,
        actor: &Actor,
        method: &str,
        path: &str,
        shard: Option<usize>,
    ) -> (u16, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/api/admin/mcp/approvals{path}"))
            .header("authorization", format!("Bearer {}", actor.token))
            .header("content-type", "application/json");
        if let Some(shard) = shard {
            request = request.header("x-universus-shard", SHARDS[shard]);
        }
        let body = match method {
            "GET" => Body::empty(),
            _ => Body::from("{}"),
        };
        let response = self
            .admin
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        let mut body: Value = serde_json::from_slice(&bytes).unwrap();
        let shown = if status < 300 { "data" } else { "error" };
        (status, body[shown].take())
    }

    async fn approve(&self, actor: &Actor, shard: usize, id: i64) -> (u16, Value) {
        self.site(actor, "POST", &format!("/{id}/approve"), Some(shard))
            .await
    }

    /// The state of a request and its outcome, from its database.
    async fn end(&self, shard: usize, id: i64) -> (String, Option<String>) {
        let approval = self.dbs[shard]
            .database()
            .mcp_approval(&StaffScope::Everywhere, id)
            .await
            .unwrap();
        (approval.status, approval.outcome)
    }

    async fn banned(&self, shard: usize, player: &Actor) -> bool {
        self.count(
            shard,
            &format!(
                "SELECT COUNT(*) FROM users WHERE is_banned AND id = {}",
                player.id
            ),
        )
        .await
            == 1
    }

    /// Approves, and stops before the change begins.
    async fn only_approve(&self, home: usize, boss: usize, target: usize, id: i64) {
        self.approve_as(home, (boss, &self.bosses[boss]), target, id)
            .await;
    }

    async fn approve_as(
        &self,
        home: usize,
        (boss, actor): (usize, &Actor),
        target: usize,
        id: i64,
    ) {
        let boss_db = &self.dbs[boss];
        let session: String = boss_db
            .client()
            .await
            .query_one(
                "SELECT session_id FROM staff_sessions WHERE user_id = $1",
                &[&actor.id],
            )
            .await
            .unwrap()
            .get(0);
        let mut staff = StaffActor::session(actor.id, &session, None);
        let (at_home, here) = (boss_db.database(), self.dbs[home].database());
        if boss != home {
            staff.introduce(&at_home, &here).await.unwrap();
            staff = staff.visiting(SHARDS[boss], &at_home);
        }
        let approval = here
            .mcp_approval(&StaffScope::Everywhere, id)
            .await
            .unwrap();
        let universe = at_home.player_universe(actor.id).await.unwrap();
        here.start_mcp_change(
            &staff,
            universe,
            &approval,
            Permission::UserBan,
            SHARDS[target],
        )
        .await
        .unwrap();
        assert_eq!(self.end(home, id).await.0, "running");
    }

    /// What the service does every few seconds, until nothing is left.
    async fn recover(&self) {
        let running = "SELECT COUNT(*) FROM mcp_approvals WHERE status = 'running'";
        for _ in 0..60 {
            finish_left_behind(&self.state, Duration::ZERO).await;
            if self.count(0, running).await + self.count(1, running).await == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        panic!("a change is still running");
    }

    /// Lets a statement fail, as if the service had stopped there.
    async fn break_at(&self, shard: usize, table: &str, event: &str, when: &str) {
        self.run(
            shard,
            &format!(
                "CREATE OR REPLACE FUNCTION crash() RETURNS TRIGGER LANGUAGE plpgsql AS
                     $$ BEGIN RAISE EXCEPTION 'crash'; END; $$;
                 CREATE TRIGGER a_crash BEFORE {event} ON {table}
                     FOR EACH ROW WHEN ({when}) EXECUTE FUNCTION crash()"
            ),
        )
        .await;
    }

    async fn repair(&self, shard: usize, table: &str) {
        self.run(shard, &format!("DROP TRIGGER a_crash ON {table}"))
            .await;
    }

    /// Waits until somebody waits for a lock on this shard.
    async fn blocked(&self, shard: usize) {
        let waiting = "SELECT COUNT(*) FROM pg_stat_activity
                       WHERE wait_event_type = 'Lock' AND datname = current_database()";
        for _ in 0..200 {
            if self.count(shard, waiting).await > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("nobody waits");
    }
}

fn state(status: &str) -> (String, Option<String>) {
    (status.to_string(), None)
}

fn stopped(outcome: &str) -> (String, Option<String>) {
    ("stopped".to_string(), Some(outcome.to_string()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_on_another_shard_waits_and_happens_once() {
    let pair = Pair::open().await;
    let clients = [pair.client(0).await, pair.client(1).await];
    let [here, there] = &pair.players;

    let order = pair.ban(there);
    let id = pair.ask(&clients[0], "ban_player", order.clone()).await;
    assert_eq!(pair.ask(&clients[0], "ban_player", order).await, id);
    assert!(!pair.banned(1, there).await);
    let requests = "SELECT COUNT(*) FROM mcp_approvals";
    assert_eq!(pair.count(0, requests).await, 1);
    assert_eq!(pair.count(1, requests).await, 0, "it is where the token is");

    // One list for all shards; a single request is never guessed.
    let other = pair.ask(&clients[1], "ban_player", pair.ban(here)).await;
    let (status, listed) = pair.site(&pair.bosses[1], "GET", "", None).await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["unavailableShards"], json!([]));
    let mut rows: Vec<_> = listed["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["shardId"].as_str(), row["targetShardId"].as_str()))
        .collect();
    rows.sort_unstable();
    let (one, two) = (Some("shard-1"), Some("shard-2"));
    assert_eq!(rows, [(one, two), (two, one)]);
    let path = format!("/{id}");
    assert_eq!(
        pair.site(&pair.bosses[0], "GET", &path, None).await,
        (409, json!("shard_required"))
    );
    let (status, seen) = pair.site(&pair.bosses[0], "GET", &path, Some(0)).await;
    assert_eq!(status, 200, "{seen}");
    assert_eq!(seen["previewError"], Value::Null, "{seen}");
    assert_eq!(seen["preview"]["target"]["playerName"], "Player2", "{seen}");
    assert_eq!(seen["targetAnswers"], true);
    assert!(!pair.banned(1, there).await, "looking changes nothing");
    assert_eq!(
        pair.approve(&pair.askers[0], 0, id).await,
        (409, json!("own_request"))
    );

    // Two at once, one of them from the shard of the change.
    let (first, second) = tokio::join!(
        pair.approve(&pair.bosses[0], 0, id),
        pair.approve(&pair.bosses[1], 0, id)
    );
    let mut statuses = [first.0, second.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409], "{first:?} {second:?}");
    let (done, late) = if first.0 == 200 {
        (first.1, second.1)
    } else {
        (second.1, first.1)
    };
    assert_eq!(done["approval"]["status"], "done", "{done}");
    assert_eq!(done["answer"]["banned"], true, "{done}");
    assert!(
        late == "approval_done" || late == "approval_running",
        "{late}"
    );
    assert!(pair.banned(1, there).await);
    assert_eq!(pair.count(1, SUSPENSIONS).await, 1);
    assert_eq!(pair.count(0, SUSPENSIONS).await, 0);
    let told = data(
        &clients[0],
        "get_approval_request",
        json!({"approvalId": id}),
    )
    .await;
    assert_eq!(told["status"], "done", "{told}");
    assert!(!told["answer"].is_null());

    // Both people are on record where it happened, and the approval at home.
    let entry = format!(
        "SELECT COUNT(*) FROM staff_audit_log AS entry
         WHERE action = 'player.ban' AND result = 'done' AND source = 'mcp'
           AND actor_user_id = {} AND to_jsonb(entry)::TEXT LIKE '%approvedBy%'",
        pair.askers[0].id
    );
    assert_eq!(pair.count(1, &entry).await, 1);
    let approved = "SELECT COUNT(*) FROM staff_audit_log
                    WHERE action = 'mcp.approval_approved' AND result = 'done'";
    assert_eq!(pair.count(0, approved).await, 1);
    let receipts = "SELECT COUNT(*) FROM mcp_change_receipts WHERE done";
    assert_eq!(pair.count(1, receipts).await, 1);

    // Both people from the other shard.
    let (status, done) = pair.approve(&pair.bosses[1], 1, other).await;
    assert_eq!(
        (status, &done["approval"]["status"]),
        (200, &json!("done")),
        "{done}"
    );
    assert!(pair.banned(0, here).await);

    // At home, approved by somebody of another shard: one transaction.
    let id = pair
        .ask(
            &clients[1],
            "unban_player",
            pair.command(json!({"userId": there.id})),
        )
        .await;
    let (status, done) = pair.approve(&pair.bosses[0], 1, id).await;
    assert_eq!(status, 200, "{done}");
    assert!(!pair.banned(1, there).await);
    assert_eq!(pair.count(1, receipts).await, 1, "no receipt is needed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_counts_for_all_shards_is_changed_on_the_first() {
    let pair = Pair::open().await;
    let client = pair.client(1).await;
    let value = "SELECT COUNT(*) FROM config_change_history";
    let (before, copied) = (pair.count(0, value).await, pair.count(1, value).await);
    let setting = pair.command(json!({"key": "combat.noob_protection_enabled", "value": "false"}));
    let id = pair.ask(&client, "set_setting", setting).await;
    let (_, seen) = pair
        .site(&pair.bosses[1], "GET", &format!("/{id}"), Some(1))
        .await;
    assert_eq!(seen["targetShardId"], "shard-1", "{seen}");
    assert_eq!(pair.count(0, value).await, before);
    let (status, done) = pair.approve(&pair.bosses[0], 1, id).await;
    assert_eq!(status, 200, "{done}");
    assert_eq!(pair.count(0, value).await, before + 1);
    assert_eq!(pair.count(1, value).await, copied);

    // A universe is stopped where it is.
    let client = pair.client(0).await;
    let stop = pair.command(json!({"universeId": 1_000_001, "text": "Back soon"}));
    let id = pair.ask(&client, "start_maintenance", stop).await;
    let (status, done) = pair.approve(&pair.bosses[0], 0, id).await;
    assert_eq!(status, 200, "{done}");
    let entry = "SELECT COUNT(*) FROM staff_audit_log
                 WHERE source = 'mcp' AND result = 'done' AND universe_id = 1000001";
    assert_eq!(pair.count(1, entry).await, 1);

    // What needs nobody else acts at once, and once.
    pair.run(
        1,
        "INSERT INTO moderation_cases (id, universe_id, subject_kind, subject_id, accused_id)
         OVERRIDING SYSTEM VALUE
         SELECT 990001, universe_id, 'player_name', id, id FROM users WHERE username = 'Player2'",
    )
    .await;
    let note = json!({"caseId": 990_001, "note": "seen", "commandId": "note-0001"});
    data(&client, "add_case_note", note.clone()).await;
    data(&client, "add_case_note", note.clone()).await;
    let entries = "SELECT COUNT(*) FROM staff_audit_log WHERE action = 'case.note'";
    assert_eq!(pair.count(1, entries).await, 1);
    assert_eq!(pair.count(0, entries).await, 0);
    let notes = "SELECT COUNT(*) FROM moderation_case_notes WHERE case_id = 990001";
    assert_eq!(pair.count(1, notes).await, 1);
    // Later the policy wants approval, and the same command comes once more.
    let mut document = everything();
    document["rules"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "ask", "effect": "needsApproval", "tools": ["add_case_note"]}));
    set_policy(&pair.dbs[0], &document).await;
    let before = pair.count(0, "SELECT COUNT(*) FROM mcp_approvals").await;
    let code = pair.no(&client, "add_case_note", note).await;
    assert_eq!(code, "command_id_reused");
    let after = pair.count(0, "SELECT COUNT(*) FROM mcp_approvals").await;
    assert_eq!(after, before);
    assert_eq!(pair.count(1, notes).await, 1);

    // After the approval, the asker uses the number that the route will get for
    // something else. Then the approved change does not count as done.
    let there = &pair.players[1];
    let ban = pair.ban(there);
    let command_id = format!("mcp-{}", ban["commandId"].as_str().unwrap());
    let id = pair.ask(&client, "ban_player", ban).await;
    pair.only_approve(0, 0, 1, id).await;
    let session: String = pair.dbs[0]
        .client()
        .await
        .query_one(
            "SELECT session_id FROM staff_sessions WHERE user_id = $1",
            &[&pair.askers[0].id],
        )
        .await
        .unwrap()
        .get(0);
    let home = pair.dbs[0].database();
    let here = pair.dbs[1].database();
    let asker = StaffActor::session(pair.askers[0].id, &session, None);
    asker.introduce(&home, &here).await.unwrap();
    let request = StaffRequest {
        command_id,
        reason: None,
        change: StaffChange::NoteCase {
            case_id: 990_001,
            note: "by hand".to_string(),
        },
    };
    here.staff_change(&asker.visiting(SHARDS[0], &home), &request)
        .await
        .unwrap();
    assert_eq!(pair.count(1, notes).await, 2);
    pair.recover().await;
    let (status, outcome) = pair.end(0, id).await;
    assert_ne!(status, "done");
    assert_eq!(outcome.as_deref(), Some("command_id_reused"));
    assert!(!pair.banned(1, there).await);
}

/// The service stops between any two steps; afterwards the change is finished.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_crash_a_change_is_finished_and_never_done_twice() {
    let pair = Pair::open().await;
    let client = pair.client(0).await;
    let there = &pair.players[1];
    let boss = &pair.bosses[0];
    let lift = "UPDATE users SET is_banned = FALSE WHERE is_banned;
                UPDATE account_suspensions SET is_active = FALSE, lifted_at = now()
                WHERE is_active";

    // After the approval, before the change.
    let id = pair.ask(&client, "ban_player", pair.ban(there)).await;
    pair.only_approve(0, 0, 1, id).await;
    assert!(!pair.banned(1, there).await);
    let told = data(&client, "get_approval_request", json!({"approvalId": id})).await;
    assert_eq!(told["status"], "running", "{told}");
    let (_, seen) = pair.site(boss, "GET", &format!("/{id}"), Some(0)).await;
    assert_eq!(seen["status"], "running");
    assert_eq!(seen["mayApprove"], false);
    assert_eq!(
        pair.approve(&pair.bosses[1], 0, id).await,
        (409, json!("approval_running"))
    );
    // Several look after it at once.
    let done = finish_left_behind(&pair.state, Duration::from_secs(60)).await;
    assert_eq!(done, 0, "it is not old enough");
    tokio::join!(pair.recover(), pair.recover(), pair.recover());
    assert_eq!(pair.end(0, id).await, state("done"));
    assert!(pair.banned(1, there).await);
    assert_eq!(pair.count(1, SUSPENSIONS).await, 1);

    // In the transaction of the change: nothing of it stays.
    pair.run(1, lift).await;
    let id = pair.ask(&client, "ban_player", pair.ban(there)).await;
    pair.break_at(1, "mcp_change_receipts", "INSERT", "NEW.done")
        .await;
    let (status, answer) = pair.approve(boss, 0, id).await;
    assert_eq!(
        (status, &answer["approval"]["status"]),
        (202, &json!("running")),
        "{answer}"
    );
    finish_left_behind(&pair.state, Duration::ZERO).await;
    assert_eq!(pair.end(0, id).await, state("running"));
    assert!(!pair.banned(1, there).await);
    pair.repair(1, "mcp_change_receipts").await;
    // The same person can go on with it, too.
    let (status, answer) = pair.approve(boss, 0, id).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(pair.count(1, SUSPENSIONS).await, 2);

    // After the change, before its end is on record at home.
    pair.run(1, lift).await;
    let id = pair.ask(&client, "ban_player", pair.ban(there)).await;
    let ends = "OLD.status = 'running' AND NEW.status <> 'running'";
    pair.break_at(0, "mcp_approvals", "UPDATE", ends).await;
    let (status, answer) = pair.approve(boss, 0, id).await;
    assert_eq!(
        (status, &answer["approval"]["status"]),
        (202, &json!("running")),
        "{answer}"
    );
    assert!(pair.banned(1, there).await);
    // Not even a loss of the rights undoes or repeats it now.
    pair.run(1, lift).await;
    pair.run(
        0,
        &format!(
            "UPDATE mcp_tokens SET revoked_at = now() WHERE user_id = {}",
            pair.askers[0].id
        ),
    )
    .await;
    pair.repair(0, "mcp_approvals").await;
    pair.recover().await;
    assert_eq!(pair.end(0, id).await, state("done"));
    assert!(!pair.banned(1, there).await);
    assert_eq!(pair.count(1, SUSPENSIONS).await, 3);

    // After it was given up, before that is on record at home: giving the right
    // back does not bring it back.
    let late = sign_in(&pair.dbs[0], "Late", "superadmin").await;
    let client = pair.client_of(0, &late).await;
    let id = pair.ask(&client, "ban_player", pair.ban(there)).await;
    pair.only_approve(0, 0, 1, id).await;
    pair.run(
        0,
        "UPDATE mcp_tokens SET revoked_at = now() WHERE revoked_at IS NULL",
    )
    .await;
    pair.break_at(0, "mcp_approvals", "UPDATE", ends).await;
    finish_left_behind(&pair.state, Duration::ZERO).await;
    assert_eq!(pair.end(0, id).await, state("running"));
    pair.run(
        0,
        "SET session_replication_role = replica; UPDATE mcp_tokens SET revoked_at = NULL",
    )
    .await;
    pair.repair(0, "mcp_approvals").await;
    pair.recover().await;
    assert_eq!(pair.end(0, id).await, stopped("requester_lost_access"));
    assert!(!pair.banned(1, there).await);
}

/// Stops the service at many moments of an approval, wherever that is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approval_that_is_cut_off_at_any_moment_has_one_end() {
    let pair = Pair::open().await;
    let client = pair.client(0).await;
    let there = &pair.players[1];
    let warned = "SELECT COUNT(*) FROM staff_audit_log
                  WHERE action = 'player.warn' AND result = 'done'";
    let warn = || pair.command(json!({"userId": there.id}));
    let id = pair.ask(&client, "warn_player", warn()).await;
    let started = std::time::Instant::now();
    let (status, answer) = pair.approve(&pair.bosses[0], 0, id).await;
    assert_eq!(status, 200, "{answer}");
    let whole = started.elapsed();
    let mut expected = pair.count(1, warned).await;
    assert_eq!(expected, 1);
    let mut left = std::collections::BTreeMap::new();
    for step in 0..40_u32 {
        // A sign-in is fresh for five minutes, and all steps may take longer.
        pair.run(
            0,
            "UPDATE auth_sessions SET authenticated_at = now(), second_factor_at = now()
             WHERE second_factor_at IS NOT NULL",
        )
        .await;
        let id = pair.ask(&client, "warn_player", warn()).await;
        let cut = whole.mul_f64(f64::from(step) / 36.0);
        let approval = pair.approve(&pair.bosses[0], 0, id);
        let answered = tokio::time::timeout(cut, approval).await;
        let before = pair.end(0, id).await.0;
        if let Ok((status, answer)) = answered {
            assert_eq!((status, before.as_str()), (200, "done"), "{step}: {answer}");
        }
        pair.recover().await;
        let after = pair.end(0, id).await;
        match before.as_str() {
            // The approval itself did not happen, and still can.
            "waiting" => {
                assert_eq!(after, state("waiting"));
                assert_eq!(pair.count(1, warned).await, expected, "step {step}");
                assert_eq!(pair.approve(&pair.bosses[0], 0, id).await.0, 200);
            }
            _ => assert_eq!(after, state("done")),
        }
        expected += 1;
        assert_eq!(pair.count(1, warned).await, expected, "step {step}");
        *left.entry(before).or_insert(0) += 1;
    }
    println!("states at the cut: {left:?}");
    assert!(left.contains_key("waiting") && left.contains_key("running"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_loses_the_right_before_the_change_stops_it() {
    let pair = Pair::open().await;
    let there = &pair.players[1];
    let roles = "SET app.staff_audited = 'yes'; DELETE FROM staff_role_grants WHERE user_id = {id}";
    let ban = "UPDATE users SET is_banned = TRUE WHERE id = {id}";
    let token = "UPDATE mcp_tokens SET revoked_at = now() WHERE user_id = {id}";
    let sign_out = "UPDATE auth_sessions SET revoked_at = now(), revoke_reason = 'logout'
                    WHERE user_id = {id}";
    // The approver is at home of the request, or on the shard of the change.
    for (index, (boss, of_asker, loss)) in [
        (0, true, token),
        (0, true, ban),
        (0, true, roles),
        (0, false, roles),
        (0, false, ban),
        (0, false, sign_out),
        (1, false, roles),
        (1, false, sign_out),
    ]
    .into_iter()
    .enumerate()
    {
        let asker = sign_in(&pair.dbs[0], &format!("AskerX{index}"), "superadmin").await;
        let approver = sign_in(&pair.dbs[boss], &format!("BossX{index}"), "superadmin").await;
        let client = pair.client_of(0, &asker).await;
        let id = pair.ask(&client, "ban_player", pair.ban(there)).await;
        pair.approve_as(0, (boss, &approver), 1, id).await;
        let (shard, who) = match of_asker {
            true => (0, &asker),
            false => (boss, &approver),
        };
        pair.run(shard, &loss.replace("{id}", &who.id.to_string()))
            .await;
        pair.recover().await;
        let outcome = match of_asker {
            true => "requester_lost_access",
            false => "approver_lost_access",
        };
        assert_eq!(pair.end(0, id).await, stopped(outcome), "{index}: {loss}");
        assert!(!pair.banned(1, there).await, "{index}: {loss}");
    }
    // An approval from long ago is not carried out any more.
    let client = pair.client(0).await;
    let id = pair.ask(&client, "ban_player", pair.ban(there)).await;
    pair.only_approve(0, 0, 1, id).await;
    pair.run(
        0,
        "SET session_replication_role = replica;
         UPDATE mcp_approvals SET decided_at = decided_at - INTERVAL '16 minutes',
             created_at = created_at - INTERVAL '16 minutes',
             expires_at = expires_at - INTERVAL '16 minutes' WHERE status = 'running'",
    )
    .await;
    pair.recover().await;
    assert_eq!(pair.end(0, id).await, stopped("not_done_in_time"));
    assert!(!pair.banned(1, there).await);
}

/// While the change runs, nobody can take the rights of either person away.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_rights_of_both_are_held_while_the_change_runs() {
    let pair = Pair::open().await;
    let client = pair.client(0).await;
    let there = pair.players[1].clone();
    let id = pair.ask(&client, "ban_player", pair.ban(&there)).await;
    pair.only_approve(0, 0, 1, id).await;
    let mut other = pair.dbs[1].client().await;
    let lock = other.transaction().await.unwrap();
    lock.execute("SELECT 1 FROM users WHERE id = $1 FOR UPDATE", &[&there.id])
        .await
        .unwrap();
    let running = tokio::spawn({
        let state = pair.state.clone();
        async move { finish_left_behind(&state, Duration::ZERO).await }
    });
    pair.blocked(1).await;
    let home = pair.dbs[0].client().await;
    home.batch_execute("SET lock_timeout = '200ms'; SET app.staff_audited = 'yes'")
        .await
        .unwrap();
    let (asker, boss) = (pair.askers[0].id, pair.bosses[0].id);
    for loss in [
        format!("UPDATE mcp_tokens SET revoked_at = now() WHERE user_id = {asker}"),
        format!("UPDATE users SET is_banned = TRUE WHERE id = {asker}"),
        format!("UPDATE users SET is_banned = TRUE WHERE id = {boss}"),
        format!(
            "UPDATE auth_sessions SET revoked_at = now(), revoke_reason = 'logout'
             WHERE user_id = {boss}"
        ),
        format!("DELETE FROM staff_sessions WHERE user_id = {boss}"),
        // Every change of roles takes this lock.
        "SELECT pg_advisory_xact_lock(7614882137)".to_string(),
    ] {
        let cause = home.batch_execute(&loss).await.expect_err(&loss);
        assert_eq!(cause.code().unwrap().code(), "55P03", "{loss}");
    }
    lock.rollback().await.unwrap();
    assert_eq!(running.await.unwrap(), 1);
    assert_eq!(pair.end(0, id).await, state("done"));
    home.batch_execute(&format!(
        "UPDATE users SET is_banned = TRUE WHERE id = {asker}"
    ))
    .await
    .expect("nothing is held afterwards");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shard_that_does_not_answer_is_named_and_waited_for() {
    let pair = Pair::open().await;
    let clients = [pair.client(0).await, pair.client(1).await];
    let [here, there] = pair.players.clone();
    let boss = &pair.bosses[0];

    // Before: nobody is asked about something that may be there, and what waits
    // goes on waiting.
    let id = pair.ask(&clients[0], "ban_player", pair.ban(&there)).await;
    pair.line.cut();
    let code = pair.no(&clients[0], "ban_player", pair.ban(&there)).await;
    assert_eq!(code, "shard_unavailable");
    assert_eq!(
        pair.approve(boss, 0, id).await,
        (503, json!("shard_unavailable"))
    );
    assert_eq!(pair.end(0, id).await, state("waiting"));
    let (status, listed) = pair.site(boss, "GET", "", None).await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["unavailableShards"], json!(["shard-2"]));
    assert_eq!(listed["approvals"][0]["shardId"], "shard-1");
    assert_eq!(listed["approvals"][0]["targetAnswers"], false, "{listed}");
    let (status, seen) = pair.site(boss, "GET", &format!("/{id}"), Some(0)).await;
    assert_eq!(status, 200, "{seen}");
    assert_eq!(seen["previewError"], "shard_unavailable", "{seen}");
    assert_eq!(seen["targetShardId"], "shard-2");
    pair.line.mend();
    let mut answer = (0, Value::Null);
    for _ in 0..60 {
        answer = pair.approve(boss, 0, id).await;
        if answer.0 == 200 {
            break;
        }
        assert_eq!(answer.0, 503, "{answer:?}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(answer.0, 200, "{answer:?}");
    assert_eq!(pair.count(1, SUSPENSIONS).await, 1);

    // During: the shard of the change is lost in the middle of it. Then the
    // shard of both people, whose rights nobody holds any more.
    for (client, target, player, boss) in [
        (
            &clients[0],
            1,
            sign_in(&pair.dbs[1], "During2", "player").await,
            0,
        ),
        (&clients[1], 0, here.clone(), 1),
    ] {
        let home = 1 - target;
        let id = pair.ask(client, "ban_player", pair.ban(&player)).await;
        pair.only_approve(home, boss, target, id).await;
        let mut other = pair.dbs[target].client().await;
        let lock = other.transaction().await.unwrap();
        lock.execute(
            "SELECT 1 FROM users WHERE id = $1 FOR UPDATE",
            &[&player.id],
        )
        .await
        .unwrap();
        let running = tokio::spawn({
            let state = pair.state.clone();
            async move { finish_left_behind(&state, Duration::ZERO).await }
        });
        pair.blocked(target).await;
        pair.line.cut();
        // The cut reaches the connections.
        tokio::time::sleep(Duration::from_millis(300)).await;
        lock.rollback().await.unwrap();
        assert_eq!(running.await.unwrap(), 0);
        assert_eq!(pair.end(home, id).await, state("running"));
        assert!(!pair.banned(target, &player).await);
        finish_left_behind(&pair.state, Duration::ZERO).await;
        assert_eq!(pair.end(home, id).await, state("running"), "still cut");
        pair.line.mend();
        pair.recover().await;
        assert_eq!(pair.end(home, id).await, state("done"));
        assert!(pair.banned(target, &player).await);
    }

    // After: the change is made, and home cannot be told.
    let late = sign_in(&pair.dbs[0], "After1", "player").await;
    let id = pair.ask(&clients[1], "ban_player", pair.ban(&late)).await;
    pair.break_at(1, "mcp_approvals", "UPDATE", "NEW.status = 'done'")
        .await;
    let (status, answer) = pair.approve(&pair.bosses[1], 1, id).await;
    assert_eq!(status, 202, "{answer}");
    pair.line.cut();
    assert!(pair.banned(0, &late).await);
    finish_left_behind(&pair.state, Duration::ZERO).await;
    assert_eq!(pair.end(1, id).await, state("running"));
    pair.repair(1, "mcp_approvals").await;
    pair.line.mend();
    pair.recover().await;
    assert_eq!(pair.end(1, id).await, state("done"));
    assert_eq!(pair.count(0, SUSPENSIONS).await, 2);
}

/// The universe of the player, of an asker and of an approver moves while three
/// requests are under way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_follows_a_player_to_another_shard() {
    let pair = Pair::open().await;
    let clients = [pair.client(0).await, pair.client(1).await];
    let mut there = Vec::new();
    for name in ["Waits", "Runs", "Crashes"] {
        there.push(sign_in(&pair.dbs[1], name, "player").await);
    }
    let waits = pair
        .ask(&clients[0], "ban_player", pair.ban(&there[0]))
        .await;
    let runs = pair
        .ask(&clients[0], "ban_player", pair.ban(&there[1]))
        .await;
    pair.only_approve(0, 1, 1, runs).await;
    let crashes = pair
        .ask(&clients[0], "ban_player", pair.ban(&there[2]))
        .await;
    pair.only_approve(0, 0, 1, crashes).await;
    let here = &pair.players[0];
    let from_there = pair.ask(&clients[1], "ban_player", pair.ban(here)).await;
    pair.only_approve(1, 1, 0, from_there).await;

    pair.run(
        0,
        "INSERT INTO shard_moves (universe_id, source_shard_id, target_shard_id)
         VALUES (1000001, 'shard-2', 'shard-1')",
    )
    .await;
    for shard in pair.router.shards() {
        assert!(pair.router.measure_shard(shard, &[]).await.unwrap());
    }
    let owners = [0, 1].map(|index| connection(index, pair.dbs[index].owner_url()));
    let mover = UniverseMover::new(pair.router.clone(), &owners)
        .unwrap()
        .alone("test");
    mover.work().await.unwrap().unwrap();
    let phase = "SELECT COUNT(*) FROM shard_moves WHERE phase = 'done'";
    assert_eq!(pair.count(0, phase).await, 1);

    // The service stops between the two shards.
    let elsewhere = "OLD.change_id IS DISTINCT FROM NEW.change_id";
    pair.break_at(0, "mcp_approvals", "UPDATE", elsewhere).await;
    finish_left_behind(&pair.state, Duration::ZERO).await;
    assert_eq!(pair.end(0, runs).await, state("running"));
    let given_up = "SELECT COUNT(*) FROM mcp_change_receipts WHERE outcome = 'player_moved'";
    assert_eq!(pair.count(1, given_up).await, 2);
    assert!(!pair.banned(0, &there[1]).await);
    pair.repair(0, "mcp_approvals").await;
    pair.recover().await;
    for (id, player) in [(runs, &there[1]), (crashes, &there[2]), (from_there, here)] {
        assert_eq!(pair.end(0, id).await, state("done"));
        assert!(pair.banned(0, player).await);
    }
    let (status, done) = pair.approve(&pair.bosses[0], 0, waits).await;
    assert_eq!(status, 200, "{done}");
    assert!(pair.banned(0, &there[0]).await);
    assert_eq!(pair.count(0, SUSPENSIONS).await, 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_number_on_two_shards_never_means_the_wrong_person() {
    let pair = Pair::open().await;
    let client = pair.client(0).await;
    let there = &pair.players[1];
    let become_twin = |name: &str, id: i32| {
        format!(
            "SET session_replication_role = replica;
             UPDATE users SET id = {id} WHERE username = '{name}'"
        )
    };
    // Asked while the number was on one shard only.
    let id = pair.ask(&client, "ban_player", pair.ban(there)).await;
    let twin = sign_in(&pair.dbs[0], "Twin", "player").await;
    pair.run(0, &become_twin("Twin", there.id)).await;
    let (status, done) = pair.approve(&pair.bosses[0], 0, id).await;
    assert_eq!(status, 200, "{done}");
    assert!(pair.banned(1, there).await);
    assert!(!pair.banned(0, there).await, "the twin of the same number");
    // From now on nobody can say who is meant.
    let requests = "SELECT COUNT(*) FROM mcp_approvals";
    let before = pair.count(0, requests).await;
    let warn = pair.command(json!({"userId": there.id}));
    let code = pair.no(&client, "warn_player", warn).await;
    assert_eq!(code, "number_on_two_shards");
    assert_eq!(pair.count(0, requests).await, before);
    pair.run(0, &become_twin("Twin", twin.id)).await;

    // The number of the person who approves belongs to a player there.
    let other = sign_in(&pair.dbs[1], "Other", "player").await;
    let boss = &pair.bosses[0];
    let second = sign_in(&pair.dbs[0], "Second", "superadmin").await;
    pair.run(1, &become_twin("Other", second.id)).await;
    let unban = pair.command(json!({"userId": there.id}));
    let id = pair.ask(&client, "unban_player", unban).await;
    assert_eq!(
        pair.approve(&second, 0, id).await,
        (409, json!("number_on_two_shards"))
    );
    assert_eq!(pair.end(0, id).await, state("waiting"));
    assert!(pair.banned(1, there).await);
    assert_eq!(pair.approve(boss, 0, id).await.0, 200);
    assert!(!pair.banned(1, there).await);
    pair.run(1, &become_twin("Other", other.id)).await;
}
