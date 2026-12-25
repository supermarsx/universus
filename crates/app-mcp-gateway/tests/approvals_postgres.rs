//! What staff let an assistant do. A tool that changes something waits for
//! approval on the admin site, acts once, and does what the route of the admin
//! site does (MCP-011).

mod support;

use std::collections::BTreeMap;

use app_admin_api::state::AppState;
use app_api_gateway::accounts::AccountRepository;
use axum::Router;
use platform_db::{ShardConnection, ShardRouter};
use platform_mcp::{find_tool, tools_of};
use platform_policy::Server;
use platform_testkit::{TestDatabase, TestServer};
use serde_json::{json, Value};
use support::signed_in::{call, sign_in, Actor};
use support::{
    call_tool, connect, data, everything, is_refused, names, set_policy, staff_token, Client,
    Servers,
};

struct Office {
    db: TestDatabase,
    admin: Router,
    servers: Servers,
    /// Asks through the assistant.
    asker: Actor,
    /// Approves on the admin site.
    boss: Actor,
    player: Actor,
}

impl Office {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        Self::with_roles(db, "superadmin", "superadmin").await
    }

    async fn with_roles(db: TestDatabase, requester: &str, colleague: &str) -> Self {
        let asker = sign_in(&db, "Asker", requester).await;
        let boss = sign_in(&db, "Boss", colleague).await;
        let player = sign_in(&db, "Subject", "player").await;
        set_policy(&db, &everything()).await;
        Self {
            admin: app_admin_api::build_router(AppState::new(db.database())),
            servers: Servers::of(&db).await,
            db,
            asker,
            boss,
            player,
        }
    }

    async fn client(&self, actor: &Actor) -> Client {
        connect(&self.servers.staff, &staff_token(&self.db, actor).await).await
    }

    async fn run(&self, statement: &str) {
        let client = self.db.client().await;
        client.batch_execute(statement).await.expect(statement);
    }

    async fn count(&self, query: &str) -> i64 {
        let client = self.db.client().await;
        client.query_one(query, &[]).await.expect(query).get(0)
    }

    async fn banned(&self) -> bool {
        self.count(&format!(
            "SELECT COUNT(*) FROM users WHERE is_banned AND id = {}",
            self.player.id
        ))
        .await
            == 1
    }

    fn ban(&self, command: &str) -> Value {
        json!({"userId": self.player.id, "endsAtUnix": null, "reason": "Cheating",
               "commandId": command})
    }

    async fn ask(&self, client: &Client, command: &str) -> i64 {
        let waiting = data(client, "ban_player", self.ban(command)).await;
        assert_eq!(waiting["status"], "waiting", "{waiting}");
        waiting["approvalId"].as_i64().unwrap()
    }

    async fn site(&self, actor: &Actor, method: &str, path: &str, body: Value) -> (u16, Value) {
        let body = (method != "GET").then_some(body);
        let (status, mut answer) = call(&self.admin, method, path, actor, body).await;
        let shown = match status.is_success() {
            true => answer["data"].take(),
            false => answer["error"].take(),
        };
        (status.as_u16(), shown)
    }

    async fn look(&self, actor: &Actor, id: i64) -> (u16, Value) {
        let path = format!("/api/admin/mcp/approvals/{id}");
        self.site(actor, "GET", &path, Value::Null).await
    }

    async fn approve(&self, actor: &Actor, id: i64) -> (u16, Value) {
        let path = format!("/api/admin/mcp/approvals/{id}/approve");
        self.site(actor, "POST", &path, json!({})).await
    }

    async fn status(&self, id: i64) -> String {
        self.look(&self.boss, id).await.1["status"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sole_admin_can_approve_once_with_recent_browser_proof() {
    let office = Office::open().await;
    let clear_boss = format!(
        "DELETE FROM staff_role_grants WHERE user_id = {}",
        office.boss.id
    );
    office.run(&clear_boss).await;
    let owner = &office.asker;
    let client = office.client(owner).await;
    let id = office.ask(&client, "ban-00001").await;
    let (status, seen) = office.look(owner, id).await;
    assert_eq!(status, 200, "{seen}");
    assert_eq!(seen["own"], true);
    assert_eq!(seen["mayApprove"], true);
    assert_eq!(seen["preview"]["target"]["playerId"], office.player.id);

    // Staff may change between opening the preview and pressing Approve.
    office
        .run(
            "INSERT INTO roles (name) VALUES ('admin'), ('approver') ON CONFLICT DO NOTHING;
         INSERT INTO role_permissions (role_id, permission_id)
         SELECT roles.id, permissions.id FROM roles, permissions
         WHERE roles.name = 'approver' AND permissions.name = 'mcp:approve'",
        )
        .await;
    for role in ["admin", "approver"] {
        office.db.grant_staff_role(office.boss.id, role).await;
        assert_eq!(
            office.approve(owner, id).await,
            (409, json!("own_request")),
            "{role}"
        );
        assert_eq!(office.look(owner, id).await.1["mayApprove"], false);
        office.run(&clear_boss).await;
    }

    office
        .run(&format!(
            "UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '3 hours',
         second_factor_at = now() - INTERVAL '3 hours' WHERE user_id = {}",
            owner.id
        ))
        .await;
    assert_eq!(
        office.approve(owner, id).await,
        (403, json!("step_up_required"))
    );
    assert!(!office.banned().await);
    office
        .run(&format!(
            "UPDATE auth_sessions SET authenticated_at = now(), second_factor_at = now()
         WHERE user_id = {}",
            owner.id
        ))
        .await;
    assert_eq!(office.look(owner, id).await.1["status"], "waiting");
    let (status, answer) = office.approve(owner, id).await;
    assert_eq!(status, 200, "{answer}");
    assert!(office.banned().await);
    assert_eq!(
        office.approve(owner, id).await,
        (409, json!("approval_done"))
    );
    assert_eq!(
        office
            .count("SELECT COUNT(*) FROM account_suspensions")
            .await,
        1
    );
    assert_eq!(
        office
            .count(&format!(
                "SELECT COUNT(*) FROM staff_audit_log WHERE action = 'mcp.approval_approved'
         AND result = 'done' AND actor_user_id = {}",
                owner.id
            ))
            .await,
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sole_admin_still_needs_the_tool_permission() {
    let db = TestDatabase::create().await;
    db.client()
        .await
        .batch_execute(
            "INSERT INTO roles (name) VALUES ('admin') ON CONFLICT DO NOTHING;
         INSERT INTO role_permissions (role_id, permission_id)
         SELECT roles.id, permissions.id FROM roles, permissions
         WHERE roles.name = 'admin' AND permissions.name IN ('mcp:approve', 'user:ban')
         ON CONFLICT DO NOTHING",
        )
        .await
        .unwrap();
    let office = Office::with_roles(db, "admin", "player").await;
    let owner = &office.asker;
    let client = office.client(owner).await;
    let id = office.ask(&client, "ban-00001").await;
    assert_eq!(office.look(owner, id).await.1["mayApprove"], true);
    office
        .run(
            "DELETE FROM role_permissions WHERE role_id = (SELECT id FROM roles WHERE name = 'admin')
             AND permission_id = (SELECT id FROM permissions WHERE name = 'user:ban')"
        )
        .await;
    let (status, seen) = office.look(owner, id).await;
    assert_eq!(status, 200, "{seen}");
    assert_eq!(seen["mayApprove"], false);
    assert_eq!(seen["previewError"], "permission_denied");
    assert_eq!(
        office.approve(owner, id).await,
        (409, json!("requester_lost_access"))
    );
    assert_eq!(office.look(owner, id).await.1["status"], "stopped");
    assert!(!office.banned().await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ban_waits_for_a_second_person_and_happens_once() {
    let office = Office::open().await;
    let client = office.client(&office.asker).await;
    let id = office.ask(&client, "ban-00001").await;
    assert!(!office.banned().await);
    // A repeated request is the same one, and another content is refused.
    assert_eq!(office.ask(&client, "ban-00001").await, id);
    let mut other = office.ban("ban-00001");
    other["reason"] = json!("Something else");
    let other = call_tool(&client, "ban_player", other).await.unwrap();
    assert_eq!(other.is_error, Some(true));
    assert_eq!(office.count("SELECT COUNT(*) FROM mcp_approvals").await, 1);

    // The approver sees what will happen, and looking does not make it happen.
    let audited = office
        .count("SELECT COUNT(*) FROM staff_audit_log WHERE action LIKE 'user.%'")
        .await;
    let (status, seen) = office.look(&office.boss, id).await;
    assert_eq!(status, 200, "{seen}");
    assert_eq!(seen["tool"], "ban_player");
    assert_eq!(seen["requestedByName"], "Asker");
    assert_eq!(
        (&seen["own"], &seen["mayApprove"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(seen["reason"], "Cheating");
    assert_eq!(seen["previewError"], Value::Null);
    let preview = &seen["preview"];
    assert_eq!(preview["target"]["playerId"], office.player.id, "{preview}");
    assert_eq!(preview["target"]["playerName"], "Subject", "{preview}");
    assert_ne!(preview["before"], preview["after"]);
    let left = seen["expiresAtUnix"].as_i64().unwrap() - seen["requestedAtUnix"].as_i64().unwrap();
    assert_eq!(left, 15 * 60);
    assert!(!office.banned().await);
    let now = office
        .count("SELECT COUNT(*) FROM staff_audit_log WHERE action LIKE 'user.%'")
        .await;
    assert_eq!(now, audited, "a preview is no action");

    // Not by the person who asked, even with a fresh proof.
    let (status, own) = office.look(&office.asker, id).await;
    assert_eq!(
        (status, &own["own"], &own["mayApprove"]),
        (200, &json!(true), &json!(false))
    );
    assert_eq!(
        office.approve(&office.asker, id).await,
        (409, json!("own_request"))
    );
    assert_eq!(office.status(id).await, "waiting");

    // Two at once.
    let second = sign_in(&office.db, "Second", "superadmin").await;
    let (one, two) = tokio::join!(
        office.approve(&office.boss, id),
        office.approve(&second, id)
    );
    let mut statuses = [one.0, two.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409], "{one:?} {two:?}");
    let late = if one.0 == 409 { one.1 } else { two.1 };
    assert_eq!(late, "approval_done");
    assert!(office.banned().await);
    assert_eq!(
        office.approve(&office.boss, id).await,
        (409, json!("approval_done"))
    );
    let suspensions = "SELECT COUNT(*) FROM account_suspensions";
    assert_eq!(office.count(suspensions).await, 1);
    let told = data(&client, "get_approval_request", json!({"approvalId": id})).await;
    assert_eq!(told["status"], "done");
    assert!(!told["answer"].is_null());

    // Both people are on record.
    let rows = office
        .db
        .client()
        .await
        .query(
            "SELECT action::TEXT, actor_user_id, source::TEXT, to_jsonb(entry)::TEXT
             FROM staff_audit_log AS entry
             WHERE result = 'done' AND (action LIKE 'mcp.approval%'
                OR to_jsonb(entry)::TEXT LIKE '%approvedBy%')
             ORDER BY id",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    let (change, approval) = (&rows[0], &rows[1]);
    assert_eq!(change.get::<_, Option<i32>>(1), Some(office.asker.id));
    assert_eq!(change.get::<_, String>(2), "mcp");
    assert_eq!(approval.get::<_, String>(0), "mcp.approval_approved");
    assert_ne!(approval.get::<_, Option<i32>>(1), Some(office.asker.id));
    let calls =
        "SELECT COUNT(*) FROM mcp_calls WHERE result = 'waiting' AND approval_id IS NOT NULL
                 AND decision = 'needs_approval'";
    assert_eq!(office.count(calls).await, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_ends_by_itself_or_by_a_no() {
    let office = Office::open().await;
    let client = office.client(&office.asker).await;
    let late = office.ask(&client, "ban-00001").await;
    office
        .run(
            "UPDATE mcp_approvals SET created_at = now() - INTERVAL '16 minutes',
                 expires_at = now() - INTERVAL '1 minute'",
        )
        .await;
    assert_eq!(
        office.approve(&office.boss, late).await,
        (409, json!("approval_expired"))
    );
    assert_eq!(office.status(late).await, "expired");

    let refused = office.ask(&client, "ban-00002").await;
    let path = format!("/api/admin/mcp/approvals/{refused}/refuse");
    let no =
        |reason: &'static str| office.site(&office.boss, "POST", &path, json!({"reason": reason}));
    assert_eq!(no(" ").await, (400, json!("reason_required")));
    let (status, answer) = no("Not enough evidence").await;
    assert_eq!(
        (status, &answer["approval"]["status"]),
        (200, &json!("refused")),
        "{answer}"
    );
    assert_eq!(
        office.approve(&office.boss, refused).await,
        (409, json!("approval_done"))
    );
    let told = data(
        &client,
        "get_approval_request",
        json!({"approvalId": refused}),
    )
    .await;
    assert_eq!(
        told["decisionReason"]["untrustedText"]
            .as_str()
            .or(told["decisionReason"].as_str()),
        Some("Not enough evidence")
    );
    assert!(!office.banned().await);
    let entries = "SELECT COUNT(*) FROM staff_audit_log WHERE action = 'mcp.approval_refused'";
    assert_eq!(
        office.count(entries).await,
        2,
        "the one without a reason too"
    );
    let (_, listed) = office
        .site(
            &office.boss,
            "GET",
            "/api/admin/mcp/approvals?status=refused",
            Value::Null,
        )
        .await;
    assert_eq!(listed["approvals"].as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn both_must_have_the_right_when_it_runs() {
    let office = Office::open().await;
    // A moderator may ban; the chief approves.
    let everything_off =
        json!({"format": 1, "servers": {"player": true, "staff": true}, "rules": []});
    for (index, change) in [
        "DELETE FROM staff_role_grants WHERE user_id = {id}",
        "UPDATE mcp_tokens SET revoked_at = now() WHERE user_id = {id}",
        "UPDATE users SET is_banned = TRUE WHERE id = {id}",
        "policy",
    ]
    .into_iter()
    .enumerate()
    {
        let asker = sign_in(&office.db, &format!("Asker{index}"), "superadmin").await;
        let client = office.client(&asker).await;
        let id = office.ask(&client, "ban-00001").await;
        if change == "policy" {
            set_policy(&office.db, &everything_off).await;
        } else {
            office
                .run(&change.replace("{id}", &asker.id.to_string()))
                .await;
        }
        assert_eq!(
            office.approve(&office.boss, id).await,
            (409, json!("requester_lost_access")),
            "{change}"
        );
        assert_eq!(office.status(id).await, "stopped", "{change}");
        assert!(!office.banned().await, "{change}");
        set_policy(&office.db, &everything()).await;
    }

    // The approver: a recent proof, the permission to approve and the one of
    // the tool. A refusal of this kind leaves the request for somebody else.
    let client = office.client(&office.asker).await;
    let id = office.ask(&client, "ban-00001").await;
    office
        .run(&format!(
            "UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '3 hours',
                 second_factor_at = now() - INTERVAL '3 hours' WHERE user_id = {}",
            office.boss.id
        ))
        .await;
    assert_eq!(
        office.approve(&office.boss, id).await,
        (403, json!("step_up_required"))
    );
    let moderator = sign_in(&office.db, "Mod", "mod").await;
    assert_eq!(
        office.approve(&moderator, id).await,
        (403, json!("permission_denied"))
    );
    // One who may approve, but not ban.
    office
        .run(
            "INSERT INTO roles (name) VALUES ('approver');
             INSERT INTO role_permissions (role_id, permission_id)
             SELECT roles.id, permissions.id FROM roles, permissions
             WHERE roles.name = 'approver' AND permissions.name = 'mcp:approve'",
        )
        .await;
    let approver = sign_in(&office.db, "Approver", "approver").await;
    let (status, seen) = office.look(&approver, id).await;
    assert_eq!(status, 200, "{seen}");
    assert_eq!(seen["mayApprove"], false);
    assert_eq!(
        (&seen["preview"], &seen["previewError"]),
        (&Value::Null, &json!("permission_denied"))
    );
    assert_eq!(
        office.approve(&approver, id).await,
        (403, json!("permission_denied"))
    );
    assert_eq!(office.status(id).await, "waiting");
    assert!(!office.banned().await);
    let second = sign_in(&office.db, "Second", "superadmin").await;
    assert_eq!(office.approve(&second, id).await.0, 200);
    assert!(office.banned().await);

    // Nobody approves what is about their own account, even with every right.
    office
        .run(
            "INSERT INTO role_permissions (role_id, permission_id)
             SELECT roles.id, permissions.id FROM roles, permissions
             WHERE roles.name = 'approver' AND permissions.name = 'user:ban'",
        )
        .await;
    let mut order = office.ban("ban-00002");
    order["userId"] = json!(approver.id);
    let waiting = data(&client, "ban_player", order).await;
    let own = waiting["approvalId"].as_i64().unwrap();
    assert_eq!(
        office.approve(&approver, own).await,
        (403, json!("own_account"))
    );
    assert_eq!(office.status(own).await, "waiting");
}

/// Whoever takes a right away while the change runs waits until it is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn both_keep_the_right_until_the_change_is_over() {
    let office = Office::open().await;
    let client = office.client(&office.asker).await;
    let id = office.ask(&client, "ban-00001").await;
    let mut other = office.db.client().await;
    let lock = other.transaction().await.unwrap();
    lock.execute(
        "SELECT 1 FROM users WHERE id = $1 FOR UPDATE",
        &[&office.player.id],
    )
    .await
    .unwrap();
    let losses = async {
        let waiting = "SELECT COUNT(*) FROM pg_stat_activity
                       WHERE wait_event_type = 'Lock' AND datname = current_database()";
        for _ in 0..200 {
            if office.count(waiting).await > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let client = office.db.client().await;
        client
            .batch_execute("SET lock_timeout = '200ms'")
            .await
            .unwrap();
        let (asker, boss) = (office.asker.id, office.boss.id);
        for loss in [
            format!("UPDATE mcp_tokens SET revoked_at = now() WHERE user_id = {asker}"),
            format!("UPDATE users SET is_banned = TRUE WHERE id = {asker}"),
            format!("UPDATE users SET is_banned = TRUE WHERE id = {boss}"),
            format!("DELETE FROM staff_sessions WHERE user_id = {boss}"),
        ] {
            let cause = client.batch_execute(&loss).await.expect_err(&loss);
            assert_eq!(cause.code().unwrap().code(), "55P03", "{loss}");
        }
        lock.rollback().await.unwrap();
    };
    let ((status, answer), ()) = tokio::join!(office.approve(&office.boss, id), losses);
    assert_eq!(status, 200, "{answer}");
    assert!(office.banned().await);
}

/// No rule makes such a tool act at once, and nothing gives it to somebody
/// whose policy, scope or role does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_policy_lets_a_destructive_tool_act_alone() {
    let office = Office::open().await;
    let client = office.client(&office.asker).await;
    for tool in client.list_all_tools().await.unwrap() {
        let known = find_tool(Server::Staff, &tool.name).unwrap();
        let description = tool.description.unwrap();
        assert_eq!(
            description.contains("does not act at once"),
            known.approval,
            "{description}"
        );
        assert_eq!(
            tool.annotations.unwrap().read_only_hint,
            Some(!known.writes)
        );
    }
    // What is harmless needs nobody, unless a rule says so.
    let case: i64 = office
        .db
        .client()
        .await
        .query_one(
            "INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
             VALUES (1, 'player_name', $1::INTEGER, $1) RETURNING id",
            &[&office.player.id],
        )
        .await
        .unwrap()
        .get(0);
    let note =
        |command: &str| json!({"caseId": case, "note": "Looked at it", "commandId": command});
    let notes =
        "SELECT COUNT(*) FROM staff_audit_log WHERE action = 'case.note' AND source = 'mcp'";
    data(&client, "add_case_note", note("note-0001")).await;
    data(&client, "add_case_note", note("note-0001")).await;
    assert_eq!(office.count(notes).await, 1);
    let mut document = everything();
    document["rules"].as_array_mut().unwrap().push(
        json!({"id": "ask", "effect": "needsApproval", "tools": ["add_case_note", "list_cases"]}),
    );
    set_policy(&office.db, &document).await;
    let waiting = data(&client, "add_case_note", note("note-0002")).await;
    assert_eq!(office.count(notes).await, 1);
    let id = waiting["approvalId"].as_i64().unwrap();
    let (status, done) = office.approve(&office.boss, id).await;
    assert_eq!(status, 200, "{done}");
    assert_eq!(office.count(notes).await, 2);
    // Nobody can approve something that is only read.
    assert!(is_refused(&client, "list_cases").await);

    let read_only = json!({"format": 1, "servers": {"player": true, "staff": true}, "rules": [
        {"id": "read", "effect": "allow", "tools": ["get_*", "list_*", "search_*"]}]});
    set_policy(&office.db, &read_only).await;
    let before = office.count("SELECT COUNT(*) FROM mcp_approvals").await;
    for tool in tools_of(Server::Staff).filter(|tool| tool.writes) {
        assert!(is_refused(&client, tool.name).await, "{}", tool.name);
    }
    set_policy(&office.db, &everything()).await;
    office
        .run(
            "UPDATE mcp_tokens SET scopes = ARRAY(SELECT unnest(scopes) EXCEPT
              SELECT unnest(ARRAY['players:write','cases:write','settings:write','universes:write',
                                  'fleets:write','bots:write']))",
        )
        .await;
    let offered = names(&client).await;
    for tool in tools_of(Server::Staff).filter(|tool| tool.writes) {
        assert!(!offered.contains(&tool.name.to_string()), "{}", tool.name);
        assert!(is_refused(&client, tool.name).await, "{}", tool.name);
    }
    assert_eq!(
        office.count("SELECT COUNT(*) FROM mcp_approvals").await,
        before
    );
}

/// MCP-012: the limits of assistants themselves, and settings that protect
/// accounts, stay out of reach.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_assistant_cannot_loosen_its_own_limits() {
    let office = Office::open().await;
    let client = office.client(&office.asker).await;
    let keys = office
        .db
        .client()
        .await
        .query(
            "SELECT parameter_key::TEXT FROM config_parameters
             WHERE parameter_key LIKE 'mcp.%' OR parameter_key LIKE 'limits.%' ORDER BY 1",
            &[],
        )
        .await
        .unwrap();
    assert!(keys.len() > 3);
    for (index, row) in keys.iter().enumerate() {
        let key: String = row.get(0);
        for (tool, mut given) in [
            (
                "set_setting",
                json!({"key": key, "value": "5", "reason": "x"}),
            ),
            ("reset_setting", json!({"key": key, "reason": "x"})),
        ] {
            given["commandId"] = json!(format!("{tool}-{index}"));
            let refused = call_tool(&client, tool, given).await.unwrap();
            assert_eq!(refused.is_error, Some(true), "{tool} {key}");
            assert!(
                format!("{refused:?}").contains("permission_denied"),
                "{key} {refused:?}"
            );
        }
    }
    assert_eq!(office.count("SELECT COUNT(*) FROM mcp_approvals").await, 0);
}

/// Takes out what differs between two runs.
fn settle(value: &mut Value) {
    match value {
        Value::Object(fields) => fields.values_mut().for_each(settle),
        Value::Array(values) => values.iter_mut().for_each(settle),
        Value::String(text) if text.len() >= 19 && text.as_bytes()[10] == b'T' => {
            *text = "a moment".to_string();
        }
        // Bots get their names by lot.
        Value::String(text) if text.ends_with(" [BOT]") => *text = "a bot".to_string(),
        Value::Number(number) if number.as_f64().is_some_and(|size| size > 1.6e9) => {
            *value = json!("a moment");
        }
        _ => {}
    }
}

/// Something for every tool to act on. The same in two databases.
async fn seed(db: &TestDatabase, app: &Router, player: &Actor) -> BTreeMap<&'static str, i64> {
    let client = db.client().await;
    let subject = player.id;
    client
        .batch_execute(&format!(
            "UPDATE planets SET metal = 5000, crystal = 5000, deuterium = 50000, metal_mine = 0,
                 crystal_mine = 0, deuterium_synthesizer = 0, small_cargo = 20, galaxy = 2,
                 system = 20 + user_id, position = 5;
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 20;
             INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
             VALUES (1, 'player_name', {subject}, {subject}), (1, 'player_name', 1, {subject}),
                    (1, 'anticheat', {subject}, {subject});
             INSERT INTO antiabuse_findings (universe_id, user_id, rule_key, rule_version,
                 severity, action, is_trial, evidence, covers_until, case_id)
             SELECT 1, {subject}, 'pushing', 0, 3, 'flag', FALSE, '{{}}', now(), id
             FROM moderation_cases WHERE subject_kind = 'anticheat';
             WITH account AS (
                 INSERT INTO users (username, email, password_hash, universe_id, is_bot)
                 VALUES ('Vega [BOT]', 'vega@bots.invalid', '!', 1, TRUE) RETURNING id)
             INSERT INTO bots (user_id, personality, difficulty, seed, active_from_hour,
                               active_hours, actions_per_hour, created_by)
             SELECT id, 'miner', 5, 1, 0, 24, 6, {subject} FROM account;"
        ))
        .await
        .unwrap();
    let planet: i32 = client
        .query_one("SELECT id FROM planets WHERE user_id = $1", &[&subject])
        .await
        .unwrap()
        .get(0);
    // One without fleets under way, whose planet can move.
    let mover = sign_in(db, "Mover", "player").await;
    let other: i32 = client
        .query_one("SELECT id FROM planets WHERE user_id = $1", &[&mover.id])
        .await
        .unwrap()
        .get(0);
    let mut ids = BTreeMap::from([
        ("userId", i64::from(subject)),
        ("planetId", i64::from(planet)),
        ("otherPlanet", i64::from(other)),
    ]);
    for (index, name) in ["fleetId", "stuckFleet", "stuckFleet2"]
        .into_iter()
        .enumerate()
    {
        let order = json!({
            "commandId": format!("fleet-{index}"), "mission": "expedition",
            "originPlanetId": planet.to_string(), "targetKind": "expedition_slot",
            "targetGalaxy": 2, "targetSystem": 40 + index, "targetPosition": 16,
            "holdSeconds": 3600, "ships": [{"shipType": "small_cargo", "count": 2}]
        });
        client
            .batch_execute("UPDATE research SET astrophysics = 20")
            .await
            .unwrap();
        let (status, sent) = call(app, "POST", "/api/fleet/send", player, Some(order)).await;
        assert_eq!(status, 200, "{sent}");
        let id: i64 = sent["data"]["fleet"]["fleetId"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        ids.insert(name, id);
    }
    for (name, query) in [
        ("caseId", "SELECT MIN(id) FROM moderation_cases"),
        ("findingId", "SELECT MIN(id) FROM antiabuse_findings"),
        ("botId", "SELECT MIN(user_id)::BIGINT FROM bots"),
    ] {
        ids.insert(name, client.query_one(query, &[]).await.unwrap().get(0));
    }
    ids
}

/// Every tool that changes something, against its route: who may, what it
/// answers, and what is on record afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_staff_write_tool_does_what_its_route_does() {
    let tools = Office::open().await;
    let routes = Office::open().await;
    let ids = seed(
        &tools.db,
        &support::signed_in::router(&tools.db),
        &tools.player,
    )
    .await;
    let same = seed(
        &routes.db,
        &support::signed_in::router(&routes.db),
        &routes.player,
    )
    .await;
    assert_eq!(ids, same);

    // Who may: an empty body changes nothing, and the right comes before it.
    let roles: Vec<String> = tools
        .db
        .database()
        .list_staff_roles()
        .await
        .unwrap()
        .into_iter()
        .map(|role| role.name)
        .collect();
    let (mut may, mut may_not) = (0, 0);
    for role in &roles {
        let actor = sign_in(&tools.db, &format!("S{role}"), role).await;
        // The same accounts there, so that ids stay equal.
        sign_in(&routes.db, &format!("S{role}"), role).await;
        let client = tools.client(&actor).await;
        let offered = names(&client).await;
        for tool in tools_of(Server::Staff).filter(|tool| tool.writes) {
            let path = tool.route.replace(":id", "999999");
            let (status, answer) =
                call(&tools.admin, tool.method, &path, &actor, Some(json!({}))).await;
            assert!(!status.is_success(), "{} {answer}", tool.name);
            let listed = offered.contains(&tool.name.to_string());
            assert_eq!(listed, status != 403, "{role} {}: {answer}", tool.name);
            if listed {
                may += 1;
            } else {
                may_not += 1;
                assert!(is_refused(&client, tool.name).await, "{role} {}", tool.name);
            }
        }
        client.cancel().await.unwrap();
    }
    assert!(may > 34 && may_not > 34, "{may} {may_not}");

    let client = tools.client(&tools.asker).await;
    routes.db.allow_staff_mcp_tokens(routes.asker.id).await;
    let text = "Back at noon";
    let user = ids["userId"];
    let steps: Vec<(&str, Value)> = vec![
        ("warn_player", json!({"userId": user})),
        ("mute_player", json!({"userId": user, "endsAtUnix": null})),
        ("unmute_player", json!({"userId": user})),
        (
            "adjust_resources",
            json!({"userId": user, "planetId": ids["planetId"], "metal": 500, "crystal": -20}),
        ),
        (
            "adjust_units",
            json!({"userId": user, "planetId": ids["planetId"], "units": {"cruiser": 3, "small_cargo": -1}}),
        ),
        (
            "set_building_level",
            json!({"userId": user, "planetId": ids["planetId"], "building": "shipyard", "level": 4}),
        ),
        ("recall_player_fleet", json!({"fleetId": ids["fleetId"]})),
        ("retry_fleet", json!({"fleetId": ids["stuckFleet"]})),
        ("send_fleet_home", json!({"fleetId": ids["stuckFleet2"]})),
        ("delete_chat_line", json!({"lineId": 0})),
        (
            "assign_case",
            json!({"caseId": ids["caseId"], "staffId": tools.asker.id}),
        ),
        (
            "add_case_note",
            json!({"caseId": ids["caseId"], "note": "Seen before"}),
        ),
        (
            "decide_case",
            json!({"caseId": ids["caseId"], "decision": "no_action"}),
        ),
        (
            "judge_finding",
            json!({"findingId": ids["findingId"], "confirmed": false}),
        ),
        ("ban_player", json!({"userId": user, "endsAtUnix": null})),
        ("unban_player", json!({"userId": user})),
        ("ban_player", json!({"userId": user, "endsAtUnix": null})),
        ("decide_appeal", json!({"appealId": 0, "accept": true})),
        (
            "set_setting",
            json!({"key": "combat.noob_protection_enabled", "value": "false"}),
        ),
        ("restore_setting", json!({"changeId": 0})),
        (
            "set_setting",
            json!({"key": "combat.noob_protection_enabled", "value": "false"}),
        ),
        (
            "reset_setting",
            json!({"key": "combat.noob_protection_enabled"}),
        ),
        (
            "create_universe",
            json!({"name": "Nova", "speed": 2, "registrationOpen": true}),
        ),
        ("set_universe_speed", json!({"universeId": 0, "speed": 3})),
        (
            "set_universe_registration",
            json!({"universeId": 0, "open": false}),
        ),
        (
            "announce_in_universe",
            json!({"universeId": 0, "text": text}),
        ),
        (
            "set_universe_state",
            json!({"universeId": 0, "state": "online"}),
        ),
        ("start_maintenance", json!({"universeId": 0, "text": text})),
        ("stop_maintenance", json!({"universeId": 0})),
        (
            "open_incident",
            json!({"title": "Slow", "status": "detected", "severity": "low"}),
        ),
        (
            "update_incident",
            json!({"incidentId": 0, "title": "Slow", "status": "resolved", "severity": "low"}),
        ),
        (
            "create_bots",
            json!({"universeId": 1, "count": 2, "difficulty": 3, "personality": "trader"}),
        ),
        (
            "configure_bot",
            json!({"botId": ids["botId"], "difficulty": 7}),
        ),
        ("pause_bot", json!({"botId": ids["botId"]})),
        ("resume_bot", json!({"botId": ids["botId"]})),
        ("pause_bots", json!({"universeId": 1, "paused": true})),
        ("remove_bot", json!({"botId": ids["botId"]})),
        (
            "move_planet",
            json!({"planetId": ids["otherPlanet"], "galaxy": 2, "system": 200, "position": 7}),
        ),
    ];
    let mut seen = Vec::new();
    for (number, (name, mut given)) in steps.into_iter().enumerate() {
        for office in [&tools, &routes] {
            // A sign-in is fresh for five minutes, and all steps may take longer.
            office
                .run(
                    "UPDATE auth_sessions SET authenticated_at = now(), second_factor_at = now()
                     WHERE second_factor_at IS NOT NULL",
                )
                .await;
            prepare(office, name, &ids).await;
        }
        let latest = match name {
            "delete_chat_line" => Some(("lineId", "SELECT MAX(id)::BIGINT FROM chat_messages")),
            "decide_appeal" => Some(("appealId", "SELECT MAX(id) FROM ban_appeals")),
            "restore_setting" => Some((
                "changeId",
                "SELECT MAX(change_id)::BIGINT FROM config_change_history",
            )),
            "update_incident" => {
                Some(("incidentId", "SELECT MAX(id)::BIGINT FROM status_incidents"))
            }
            _ if given["universeId"] == 0 => Some(("universeId", "SELECT MAX(id) FROM universes")),
            _ => None,
        };
        if let Some((field, query)) = latest {
            let id = tools.count(query).await;
            assert_eq!(id, routes.count(query).await, "{name}");
            given[field] = json!(id);
        }
        let tool = find_tool(Server::Staff, name).unwrap();
        if tool.params.iter().any(|param| param.name == "reason") {
            given["reason"] = json!("Because");
        }
        given["commandId"] = json!(format!("change-{number}"));
        let wire = tool
            .request(given.as_object().unwrap(), i64::from(tools.asker.id))
            .unwrap();
        let mut said = data(&client, name, given).await;
        let approval = tool.approval.then(|| {
            assert_eq!(said["status"], "waiting", "{name}");
            said["approvalId"].as_i64().unwrap()
        });
        if let Some(id) = approval {
            let (_, shown) = tools.look(&tools.boss, id).await;
            assert_eq!(shown["previewError"], Value::Null, "{name}: {shown}");
            assert!(shown["preview"]["target"].is_object(), "{name}: {shown}");
            // A rehearsal is undone, but the numbers it drew are used up.
            same_numbers(&tools, &routes).await;
        }
        let (status, mut there) = call(
            &routes.admin,
            wire.method,
            &wire.target,
            &routes.asker,
            wire.body,
        )
        .await;
        assert_eq!(status, 200, "{name}: {there}");
        let mut there = there["data"].take();
        if let Some(id) = approval {
            let (status, mut done) = tools.approve(&tools.boss, id).await;
            assert_eq!(status, 200, "{name}: {done}");
            said = done["answer"].take();
        } else {
            // The assistant gets texts of players marked.
            there = platform_mcp::mark_untrusted(there);
        }
        settle(&mut said);
        settle(&mut there);
        assert_eq!(said, there, "{name}");

        // The same action is on record, with the same states before and after.
        let mut records = Vec::new();
        for office in [&tools, &routes] {
            let row = office
                .db
                .client()
                .await
                .query_one(
                    "SELECT to_jsonb(entry) FROM staff_audit_log AS entry
                     WHERE action NOT LIKE 'mcp.%' ORDER BY id DESC LIMIT 1",
                    &[],
                )
                .await
                .unwrap();
            let mut entry: Value = row.get(0);
            let entry = entry.as_object_mut().unwrap();
            for field in [
                "id",
                "source",
                "session_id",
                "command_id",
                "mcp_token_id",
                "client_address",
                "transaction_id",
            ] {
                entry.remove(field);
            }
            for state in entry.values_mut().filter_map(Value::as_object_mut) {
                state.remove("approvedBy");
                state.remove("approvalId");
            }
            let mut entry = Value::Object(entry.clone());
            settle(&mut entry);
            records.push(entry);
        }
        assert_eq!(records[0], records[1], "{name}");
        seen.push(name);
    }
    for tool in tools_of(Server::Staff).filter(|tool| tool.writes) {
        assert!(seen.contains(&tool.name), "{} was not compared", tool.name);
    }
}

/// Lets the next rows of the other database get the same ids.
async fn same_numbers(from: &Office, to: &Office) {
    let there = to.db.client().await;
    for row in from
        .db
        .client()
        .await
        .query(
            "SELECT format('%I.%I', schemaname, sequencename), last_value FROM pg_sequences
             WHERE last_value IS NOT NULL AND sequencename !~ '^(mcp_|staff_audit)'",
            &[],
        )
        .await
        .unwrap()
    {
        let (name, value): (String, i64) = (row.get(0), row.get(1));
        there
            .execute("SELECT setval($1::TEXT::REGCLASS, $2)", &[&name, &value])
            .await
            .unwrap();
    }
}

/// What has to be there before a step.
async fn prepare(office: &Office, name: &str, ids: &BTreeMap<&'static str, i64>) {
    match name {
        "retry_fleet" | "send_fleet_home" => {
            let fleet = if name == "retry_fleet" {
                ids["stuckFleet"]
            } else {
                ids["stuckFleet2"]
            };
            office
                .run(&format!(
                    "UPDATE fleets SET failed_attempts = 5, retry_at = now() + INTERVAL '1 hour'
                     WHERE id = {fleet}"
                ))
                .await;
        }
        "delete_chat_line" => {
            office
                .run(&format!(
                    "INSERT INTO chat_messages (user_id, channel_id, message)
                     SELECT {}, MIN(id), 'Bad words' FROM chat_channels
                     WHERE universe_id = 1 AND channel_type = 'global'",
                    ids["userId"]
                ))
                .await;
        }
        "decide_appeal" => {
            office
                .run(&format!(
                    // Nobody decides about their own ban.
                    "UPDATE account_suspensions SET suspended_by = {} WHERE is_active;
                     INSERT INTO ban_appeals (ban_id, user_id, universe_id, appeal_text)
                     SELECT id, user_id, 1, 'I am innocent' FROM account_suspensions
                     WHERE is_active",
                    office.boss.id
                ))
                .await;
        }
        _ => {}
    }
}

/// What it is about has to be certain before anybody is asked. The changes
/// themselves are in changes_across_shards_postgres.rs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_whose_shard_is_not_certain_is_refused_before_anybody_is_asked() {
    let dbs = [
        TestDatabase::create().await,
        TestServer::start().await.create_database().await,
    ];
    let connection = |index: usize| ShardConnection {
        shard_id: format!("shard-{}", index + 1),
        database_url: dbs[index].connection_url(),
    };
    let router = ShardRouter::connect(
        Some(&dbs[0].connection_url()),
        &[connection(0), connection(1)],
        vec![7; 32],
    )
    .unwrap();
    router.start().await.unwrap();
    for shard in router.shards() {
        router.maintain_shard(shard).await.unwrap();
    }
    let run = |index: usize, statement: String| {
        let db = &dbs[index];
        async move { db.client().await.batch_execute(&statement).await.unwrap() }
    };
    let first = sign_in(&dbs[0], "First", "superadmin").await;
    let here = sign_in(&dbs[0], "Here", "player").await;
    run(1, "ALTER SEQUENCE users_id_seq RESTART WITH 900001".into()).await;
    let second = sign_in(&dbs[1], "Second", "superadmin").await;
    let there = sign_in(&dbs[1], "There", "player").await;
    set_policy(&dbs[0], &everything()).await;
    let servers = Servers::start(dbs[0].database(), AccountRepository::sharded(router)).await;
    let clients = [
        connect(&servers.staff, &staff_token(&dbs[0], &first).await).await,
        connect(&servers.staff, &staff_token(&dbs[1], &second).await).await,
    ];
    let ban = |id: i32, command: &str| json!({"userId": id, "endsAtUnix": null, "reason": "Cheating", "commandId": command});
    let refused = |index: usize, tool: &'static str, arguments: Value, code: &'static str| {
        let client = &clients[index];
        async move {
            let answer = call_tool(client, tool, arguments).await.unwrap();
            let told = answer.structured_content.clone().unwrap_or_default();
            assert_eq!(answer.is_error, Some(true), "{tool}: {told}");
            let said = &told["data"]["answer"];
            assert_eq!(said["error"]["untrustedText"], code, "{tool}: {told}");
            let reason = said["reason"]["untrustedText"].to_string();
            assert!(reason.contains("Nothing was done"), "{reason}");
        }
    };
    // Harmless changes that need nobody else are no exception.
    let make_case =
        "INSERT INTO moderation_cases (id, universe_id, subject_kind, subject_id, accused_id)
                     OVERRIDING SYSTEM VALUE
                     SELECT 990001, universe_id, 'player_name', id, id
                     FROM users WHERE username IN ('Here', 'There')";
    for shard in [0, 1] {
        run(shard, make_case.into()).await;
    }
    let other = "number_on_two_shards";
    let note = json!({"caseId": 990_001, "note": "seen", "commandId": "note-0001"});
    refused(0, "add_case_note", note, other).await;
    // The same number twice, from before there were shards.
    let twin = format!("UPDATE users SET id = {} WHERE username = 'Twin'", here.id);
    sign_in(&dbs[1], "Twin", "player").await;
    run(1, format!("SET session_replication_role = replica; {twin}")).await;
    refused(0, "ban_player", ban(here.id, "ban-twin1"), other).await;
    run(
        1,
        format!(
            "SET session_replication_role = replica;
                    UPDATE users SET id = 990002 WHERE id = {}",
            here.id
        ),
    )
    .await;
    // Whoever does not know does nothing.
    run(1, "ALTER TABLE planets RENAME TO hidden".into()).await;
    let mv = json!({"planetId": 7, "galaxy": 1, "system": 2, "position": 3, "reason": "x",
                    "commandId": "move-0001"});
    refused(0, "move_planet", mv, "shard_unavailable").await;
    run(1, "ALTER TABLE hidden RENAME TO planets".into()).await;
    for db in &dbs {
        let done = "SELECT (SELECT COUNT(*) FROM mcp_approvals)
                         + (SELECT COUNT(*) FROM users WHERE is_banned AND universe_id <> 0)
                         + (SELECT COUNT(*) FROM moderation_case_notes)";
        let row = db.client().await.query_one(done, &[]).await.unwrap();
        assert_eq!(row.get::<_, i64>(0), 0);
    }
    // What is at home is asked for as before, on both.
    for (index, player) in [(0, here.id), (1, there.id)] {
        let waiting = data(&clients[index], "ban_player", ban(player, "ban-home1")).await;
        assert_eq!(waiting["status"], "waiting", "{waiting}");
    }
}
