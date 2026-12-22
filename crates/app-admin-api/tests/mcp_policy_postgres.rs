//! The policy pages of the MCP servers, over HTTP and a real database.

use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use platform_db::{AuthSessionCreateInput, Database};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

const POLICY: &str = "/api/admin/mcp/policy";

struct Site {
    db: TestDatabase,
    database: Database,
    app: Router,
}

struct Person {
    id: i32,
    token: String,
    session_id: String,
}

impl Site {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let database = db.database();
        let app = app_admin_api::build_router(AppState::new(database.clone()));
        Self { db, database, app }
    }

    async fn sign_in(&self, name: &str, role: &str) -> Person {
        let client = self.db.client().await;
        let id: i32 = client
            .query_one(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 VALUES ($1::TEXT, $1::TEXT || '@example.test', '!test!', 1) RETURNING id",
                &[&name],
            )
            .await
            .unwrap()
            .get(0);
        self.db.grant_staff_role(id, role).await;
        let session_id = platform_auth::generate_secure_id();
        let issue = self
            .database
            .create_auth_session(AuthSessionCreateInput {
                account_id: id.to_string(),
                session_id: session_id.clone(),
                family_id: platform_auth::generate_secure_id(),
                refresh_token_digest: platform_auth::refresh_token_digest(&session_id).to_vec(),
                refresh_expiry_seconds: 3_600,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![0; 32],
            })
            .await
            .unwrap();
        self.db.open_staff_session(&session_id).await;
        let token = platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &id.to_string(),
            name,
            None,
            "player",
            Some(1),
            &session_id,
            issue.principal.auth_epoch,
        )
        .unwrap();
        Person {
            id,
            token,
            session_id,
        }
    }

    async fn ask(
        &self,
        person: &Person,
        method: &str,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {}", person.token))
            .header("content-type", "application/json")
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)));
        (status, body)
    }

    async fn get(&self, person: &Person, path: &str) -> Value {
        let (status, body) = self.ask(person, "GET", path, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }
}

#[tokio::test]
async fn a_policy_is_edited_compared_and_taken_back() {
    let site = Site::open().await;
    let boss = site.sign_in("Boss", "superadmin").await;
    let moderator = site.sign_in("Mod", "mod").await;
    let page = site.get(&boss, POLICY).await;
    assert_eq!(page["unreadable"], Value::Null);
    assert_eq!(page["document"]["servers"]["staff"], false);
    let tools = page["tools"].as_array().unwrap();
    assert!(tools.len() > 40);
    let tool = |name: &str| tools.iter().find(|tool| tool["name"] == name).unwrap();
    let marks = |name: &str| {
        let tool = tool(name);
        [&tool["writes"], &tool["needsApproval"], &tool["approvable"]].map(|mark| mark == true)
    };
    assert_eq!(marks("list_fleets"), [false; 3]);
    assert_eq!(marks("send_fleet"), [true, false, false]);
    assert_eq!(marks("assign_case"), [true, false, true]);
    assert_eq!(marks("ban_player"), [true; 3]);
    assert_eq!(
        tool("build_building")["measures"],
        json!(["total.ships", "total.resources"])
    );
    let (status, _) = site.ask(&moderator, "GET", POLICY, Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let with_rule = |rule: Value| {
        let mut document = page["document"].clone();
        document["rules"].as_array_mut().unwrap().push(rule);
        json!({"baseVersion": 1, "document": document, "reason": "Less for everybody"})
    };
    // A misspelt name would protect nothing, silently.
    for (rule, field) in [
        (
            json!({"id": "x", "effect": "deny", "tools": ["get_fleat"]}),
            "tools",
        ),
        (
            json!({"id": "x", "effect": "deny", "roles": ["moderater"]}),
            "roles",
        ),
        (json!({"id": "players-read", "effect": "deny"}), "id"),
        // The price of a building is not known before it is ordered.
        (
            json!({"id": "x", "effect": "allow", "servers": ["player"],
                   "tools": ["build_building"], "budgets": [
                       {"measure": "value", "amount": 5, "seconds": 60, "per": "person"}]}),
            "budgets",
        ),
        (
            json!({"id": "x", "effect": "needsApproval", "servers": ["player"],
                   "tools": ["send_fleet"]}),
            "effect",
        ),
        (
            json!({"id": "x", "effect": "deny", "tolls": []}),
            "document",
        ),
    ] {
        let (status, answer) = site.ask(&boss, "POST", POLICY, with_rule(rule)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(answer["error"], "policy_invalid");
        assert_eq!(answer["problems"][0]["field"], field, "{answer}");
    }
    let rule = json!({"id": "no-fleets", "effect": "deny", "tools": ["*fleet*"]});
    let (status, _) = site.ask(&boss, "POST", POLICY, with_rule(rule)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let rule = json!({"id": "no-fleets", "effect": "deny", "tools": ["list_fleets"]});
    let (status, saved) = site
        .ask(&boss, "POST", POLICY, with_rule(rule.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let second = saved["data"]["current"]["version"].as_i64().unwrap();
    let (status, answer) = site.ask(&boss, "POST", POLICY, with_rule(rule)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(answer["error"], "policy_changed");

    let shown = site
        .get(&boss, &format!("{POLICY}/versions/{second}"))
        .await;
    assert_eq!(shown["comparedWith"]["version"], 1);
    let changes = shown["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["part"], "rule:no-fleets");

    let (status, switched) = site
        .ask(
            &boss,
            "POST",
            "/api/admin/mcp/servers/staff",
            json!({"on": true, "reason": "Start"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{switched}");
    // Access for apps is a switch, too, although old documents do not name it.
    assert_eq!(
        switched["data"]["document"]["servers"]["oauth"],
        Value::Null
    );
    let (status, switched) = site
        .ask(
            &boss,
            "POST",
            "/api/admin/mcp/servers/oauth",
            json!({"on": false, "reason": "No apps"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{switched}");
    assert_eq!(switched["data"]["document"]["servers"]["oauth"], false);
    let third = switched["data"]["current"]["version"].clone();
    let (status, restored) = site
        .ask(
            &boss,
            "POST",
            &format!("{POLICY}/versions/1/restore"),
            json!({"baseVersion": third, "reason": "Back"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert_eq!(restored["data"]["document"], page["document"]);
    let versions = site.get(&boss, &format!("{POLICY}/versions")).await;
    assert_eq!(versions["versions"].as_array().unwrap().len(), 5);

    // Without a recent proof nothing changes.
    site.db
        .client()
        .await
        .execute(
            "UPDATE auth_sessions SET authenticated_at = now() - interval '1 hour'
             WHERE session_id = $1",
            &[&boss.session_id],
        )
        .await
        .unwrap();
    let off = json!({"on": false, "reason": "x"});
    let (status, answer) = site
        .ask(&boss, "POST", "/api/admin/mcp/servers/player", off)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(answer["error"], "step_up_required");
}

#[tokio::test]
async fn the_test_tool_names_the_deciding_rule_and_works_on_drafts() {
    let site = Site::open().await;
    let boss = site.sign_in("Boss", "superadmin").await;
    let moderator = site.sign_in("Mod", "mod").await;
    let test = |fields: Value| {
        let mut body = json!({"server": "player", "tool": "list_planets", "universeId": 1,
                              "userId": moderator.id});
        for (key, value) in fields.as_object().unwrap() {
            body[key] = value.clone();
        }
        let (site, boss) = (&site, &boss);
        async move {
            let (status, answer) = site
                .ask(boss, "POST", "/api/admin/mcp/policy/test", body)
                .await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let data = answer["data"].clone();
            (
                data["decision"].as_str().unwrap().to_string(),
                data["reason"].as_str().unwrap().to_string(),
                data["rule"].clone(),
            )
        }
    };
    let expect = |decision: &str, reason: &str, rule: Value| {
        (decision.to_string(), reason.to_string(), rule)
    };
    assert_eq!(
        test(json!({})).await,
        expect("allow", "rule", json!("players-read"))
    );
    assert_eq!(
        test(json!({"scopes": ["fleet:read"]})).await,
        expect("deny", "scope", Value::Null)
    );
    assert_eq!(
        test(json!({"arguments": {"planetId": 1}})).await,
        expect("deny", "arguments", Value::Null)
    );
    assert_eq!(
        test(json!({"tool": "no_such_tool"})).await,
        expect("deny", "unknown_tool", Value::Null)
    );
    // The first policy lets nobody change anything.
    assert_eq!(
        test(json!({"tool": "send_fleet"})).await,
        expect("deny", "no_rule", Value::Null)
    );
    assert_eq!(
        test(json!({"server": "staff", "tool": "list_cases"})).await,
        expect("deny", "server_off", Value::Null)
    );
    let draft = json!({"format": 1, "servers": {"player": true, "staff": true}, "rules": [
        {"id": "all", "effect": "allow"},
        {"id": "nights", "effect": "deny", "time": {"from": "22:00", "until": "06:00"}},
    ]});
    let staff = |tool: &str, at: i64| json!({"server": "staff", "tool": tool, "document": draft, "atUnix": at});
    assert_eq!(
        test(staff("list_cases", 12 * 3_600)).await,
        expect("allow", "rule", json!("all"))
    );
    assert_eq!(
        test(staff("list_cases", 23 * 3_600)).await,
        expect("deny", "rule", json!("nights"))
    );
    // What would act on a player waits for a person, whatever the rule says.
    let warn = |rules: Value| {
        json!({"server": "staff", "tool": "warn_player", "atUnix": 12 * 3_600,
               "arguments": {"userId": 1, "reason": "x", "commandId": "command-1"},
               "document": {"format": 1, "servers": {"player": true, "staff": true}, "rules": rules}})
    };
    let allow = json!([{"id": "all", "effect": "allow"}]);
    assert_eq!(
        test(warn(allow)).await,
        expect("needs_approval", "rule", json!("all"))
    );
    // The policy allows it, the role does not.
    assert_eq!(
        test(staff("search_audit", 12 * 3_600)).await,
        expect("deny", "permission", Value::Null)
    );
    // Testing changed nothing.
    assert_eq!(site.get(&boss, POLICY).await["current"]["version"], 1);
}

#[tokio::test]
async fn staff_make_tokens_for_themselves_and_security_ends_them() {
    const TOKENS: &str = "/api/admin/mcp/tokens";
    let site = Site::open().await;
    let boss = site.sign_in("Boss", "superadmin").await;
    let moderator = site.sign_in("Mod", "mod").await;
    let desk = json!({"name": "Desk", "scopes": ["cases:read"], "days": 7});
    for (method, body) in [("GET", Value::Null), ("POST", desk)] {
        let (status, answer) = site.ask(&moderator, method, TOKENS, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "no default role but one");
        assert_eq!(answer["error"], "permission_denied");
    }
    site.db.allow_staff_mcp_tokens(moderator.id).await;
    let page = site.get(&moderator, TOKENS).await;
    let offered: Vec<_> = page["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scope| scope["scope"].as_str().unwrap())
        .collect();
    assert!(offered.contains(&"cases:read") && !offered.contains(&"audit:read"));
    assert_eq!(page["maxDays"], 7);

    let wanted = |days: i32| json!({"name": "Desk", "scopes": ["cases:read"], "days": days});
    let (status, _) = site.ask(&moderator, "POST", TOKENS, wanted(8)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let mut ids = Vec::new();
    for _ in 0..2 {
        let (status, made) = site.ask(&moderator, "POST", TOKENS, wanted(7)).await;
        assert_eq!(status, StatusCode::OK, "{made}");
        ids.push(made["data"]["token"]["id"].as_i64().unwrap());
    }
    // Somebody else's own tokens are not these.
    let (status, _) = site
        .ask(
            &boss,
            "DELETE",
            &format!("{TOKENS}/{}", ids[0]),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = site
        .ask(
            &moderator,
            "DELETE",
            &format!("{TOKENS}/{}", ids[0]),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let of_mod = format!("/api/admin/mcp/users/{}/tokens", moderator.id);
    let (status, _) = site.ask(&moderator, "GET", &of_mod, Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, answer) = site
        .ask(
            &boss,
            "POST",
            &format!("{of_mod}/revoke"),
            json!({"reason": "Lost laptop"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["revoked"], 1);
    let left = site.get(&boss, &of_mod).await;
    assert!(left["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .all(|token| token["usable"] == false));

    // No open admin session, no token.
    site.db
        .client()
        .await
        .execute(
            "DELETE FROM staff_sessions WHERE session_id = $1",
            &[&moderator.session_id],
        )
        .await
        .unwrap();
    let (status, answer) = site.ask(&moderator, "POST", TOKENS, wanted(1)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(answer["error"], "admin_session_required");
}
