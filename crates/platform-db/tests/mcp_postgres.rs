//! Tokens, policy versions and call records of the MCP servers.

use game_universe::{LocalizedText, UniverseState};
use platform_db::{
    AccountCreateInput, AuthSessionCreateInput, Database, IssuedMcpToken, McpCallFilter,
    McpCallStart, McpPolicyChange, McpServerKind, McpTokenRequest, StaffActor, StaffError,
    StaffScope, UniverseActor, UniverseChange, UniverseCreateInput,
};
use platform_testkit::TestDatabase;
use serde_json::json;
use tokio_postgres::Client;

const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};

async fn account(database: &Database, name: &str) -> i32 {
    database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{name}@example.test"),
            password_hash: "!test!".to_string(),
        })
        .await
        .unwrap()
        .id
        .parse()
        .unwrap()
}

fn request(days: i32) -> McpTokenRequest {
    McpTokenRequest {
        name: "Laptop".to_string(),
        scopes: vec!["empire:read".to_string()],
        days,
    }
}

async fn issue(database: &Database, user_id: i32) -> IssuedMcpToken {
    database
        .issue_player_mcp_token(user_id, 1, 0, &request(30))
        .await
        .expect("token")
}

async fn accepted(database: &Database, token: &IssuedMcpToken) -> bool {
    let kind = if token.token.server == "staff" {
        McpServerKind::Staff
    } else {
        McpServerKind::Player
    };
    database
        .live_mcp_token(kind, &token.secret)
        .await
        .unwrap()
        .is_some()
}

/// A member of staff with an open admin session.
async fn staff(db: &TestDatabase, name: &str, role: &str) -> (i32, StaffActor) {
    let database = db.database();
    let user_id = account(&database, name).await;
    db.grant_staff_role(user_id, role).await;
    let session_id = platform_auth::generate_secure_id();
    database
        .create_auth_session(AuthSessionCreateInput {
            account_id: user_id.to_string(),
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
    db.open_staff_session(&session_id).await;
    (user_id, StaffActor::session(user_id, &session_id, None))
}

async fn staff_token(database: &Database, actor: &StaffActor) -> IssuedMcpToken {
    let access = database.staff_access(actor).await.unwrap().unwrap();
    database
        .issue_staff_mcp_token(actor, &access, &request(7))
        .await
        .expect("staff token")
}

async fn run(client: &Client, statement: &str) {
    client.batch_execute(statement).await.expect(statement);
}

fn call(token: &IssuedMcpToken, user_id: i32) -> McpCallStart {
    McpCallStart {
        server: McpServerKind::Player,
        universe_id: 1,
        user_id,
        token_id: token.token.id,
        client: Some("Example".to_string()),
        tool: "list_planets".to_string(),
        arguments: json!({}),
        decision: "allow",
        reason: "rule".to_string(),
        rule_id: Some("players-read".to_string()),
        policy_version: Some(1),
    }
}

#[tokio::test]
async fn a_token_is_kept_as_a_digest_and_ends_with_the_next_call() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let player = account(&database, "Nova").await;
    let token = issue(&database, player).await;

    let stored: String = client
        .query_one("SELECT to_jsonb(token)::TEXT FROM mcp_tokens AS token", &[])
        .await
        .unwrap()
        .get(0);
    assert!(!stored.contains(&token.secret[6..]), "{stored}");

    let found = database
        .live_mcp_token(McpServerKind::Player, &token.secret)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((found.user_id, found.universe_id), (player, 1));
    assert_eq!(found.session.role, "player");
    // Of the other server, of another universe, or one letter off: not a token.
    let wrong = [
        (McpServerKind::Staff, token.secret.clone()),
        (McpServerKind::Staff, token.secret.replacen("uvp", "uvs", 1)),
        (
            McpServerKind::Player,
            token.secret.replacen("uvp_1", "uvp_2", 1),
        ),
        (McpServerKind::Player, format!("{}x", token.secret)),
    ];
    for (server, secret) in wrong {
        assert!(database
            .live_mcp_token(server, &secret)
            .await
            .unwrap()
            .is_none());
    }

    // Only its owner can end it.
    let other = account(&database, "Rival").await;
    assert_eq!(
        database
            .revoke_player_mcp_token(1, other, token.token.id)
            .await,
        Err(StaffError::NotFound)
    );
    assert!(accepted(&database, &token).await);
    database
        .revoke_player_mcp_token(1, player, token.token.id)
        .await
        .unwrap();
    assert!(!accepted(&database, &token).await);
}

#[tokio::test]
async fn the_account_decides_at_every_call() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    for (index, change) in [
        "UPDATE users SET is_banned = TRUE WHERE id = $1",
        "UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = $1",
        "UPDATE users SET privacy_erasure_pending = TRUE WHERE id = $1",
        "UPDATE mcp_tokens SET created_at = now() - interval '2 days',
                expires_at = now() - interval '1 second' WHERE user_id = $1",
        "INSERT INTO auth_second_factors
            (user_id, secret_key_id, secret_nonce, secret_ciphertext, confirmed_at)
         VALUES ($1, 'test', decode(repeat('00', 12), 'hex'), decode(repeat('00', 36), 'hex'),
                 now())",
    ]
    .into_iter()
    .enumerate()
    {
        let player = account(&database, &format!("Player{index}")).await;
        let token = issue(&database, player).await;
        assert!(accepted(&database, &token).await);
        client.execute(change, &[&player]).await.expect(change);
        assert!(!accepted(&database, &token).await, "{change}");
        let row = &database
            .mcp_tokens_of(Some(McpServerKind::Player), 1, player)
            .await
            .unwrap()[0];
        assert!(!row.usable, "{change}");
    }

    // The operator allows a shorter life than the token was made for.
    let player = account(&database, "Patient").await;
    let token = issue(&database, player).await;
    run(
        &client,
        "UPDATE mcp_tokens SET created_at = now() - interval '3 days';
         UPDATE config_parameters SET current_value = '5' WHERE parameter_key = 'mcp.token_days_max'",
    )
    .await;
    assert!(accepted(&database, &token).await);
    run(
        &client,
        "UPDATE config_parameters SET current_value = '2' WHERE parameter_key = 'mcp.token_days_max'",
    )
    .await;
    assert!(!accepted(&database, &token).await);
}

#[tokio::test]
async fn tokens_have_bounds() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let player = account(&database, "Nova").await;
    let ask = |request: McpTokenRequest, epoch| {
        let database = database.clone();
        async move {
            database
                .issue_player_mcp_token(player, 1, epoch, &request)
                .await
                .map(drop)
        }
    };
    for days in [0, -1, 366] {
        assert_eq!(
            ask(request(days), 0).await,
            Err(StaffError::Invalid("days"))
        );
    }
    for name in ["", "  ", "a\nb", &"x".repeat(61)] {
        let named = McpTokenRequest {
            name: name.to_string(),
            ..request(1)
        };
        assert_eq!(ask(named, 0).await, Err(StaffError::Invalid("name")));
    }
    let nothing = McpTokenRequest {
        scopes: Vec::new(),
        ..request(1)
    };
    assert_eq!(ask(nothing, 0).await, Err(StaffError::Invalid("scopes")));
    // The password was changed after the session was checked.
    assert_eq!(ask(request(1), 5).await, Err(StaffError::SessionRequired));

    let all: Vec<_> = (0..15).map(|_| tokio::spawn(ask(request(1), 0))).collect();
    let mut made = 0;
    for one in all {
        match one.await.unwrap() {
            Ok(()) => made += 1,
            Err(refused) => assert_eq!(refused, StaffError::Conflict("too_many_tokens")),
        }
    }
    assert_eq!(made, 10);
}

#[tokio::test]
async fn a_staff_token_needs_the_role_and_the_same_second_factor() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    for (index, change) in [
        "DELETE FROM staff_role_grants WHERE user_id = $1",
        "DELETE FROM staff_role_grants USING roles
         WHERE roles.id = role_id AND roles.name = 'mcp_user' AND user_id = $1",
        "DELETE FROM auth_second_factors WHERE user_id = $1",
        "DELETE FROM staff_factor_approvals WHERE user_id = $1",
        "UPDATE auth_second_factors SET confirmed_at = now() WHERE user_id = $1",
        "UPDATE users SET is_banned = TRUE WHERE id = $1",
    ]
    .into_iter()
    .enumerate()
    {
        let (user_id, actor) = staff(&db, &format!("Staff{index}"), "mod").await;
        db.allow_staff_mcp_tokens(user_id).await;
        let token = staff_token(&database, &actor).await;
        let reader = StaffActor::mcp(user_id, token.token.id, None);
        let access = database.staff_access(&reader).await.unwrap().unwrap();
        assert!(!access.recently_proved);
        assert_eq!(access.roles, ["mcp_user", "mod"]);
        client.execute(change, &[&user_id]).await.expect(change);
        assert!(!accepted(&database, &token).await, "{change}");
        assert_eq!(
            database.staff_access(&reader).await.unwrap(),
            None,
            "{change}"
        );
    }
    let entries: i64 = client
        .query_one(
            "SELECT COUNT(*) FROM staff_audit_log WHERE action = 'mcp.credential_issued'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(entries, 6);
}

#[tokio::test]
async fn a_token_neither_changes_anything_nor_makes_another() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (user_id, actor) = staff(&db, "Boss", "superadmin").await;
    let token = staff_token(&database, &actor).await;
    let reader = StaffActor::mcp(user_id, token.token.id, None);
    let access = database.staff_access(&reader).await.unwrap().unwrap();

    let switch = McpPolicyChange::Switch {
        server: "staff",
        on: true,
    };
    assert_eq!(
        database
            .change_mcp_policy(&reader, &switch, "because")
            .await,
        Err(StaffError::SessionRequired)
    );
    assert_eq!(
        database
            .issue_staff_mcp_token(&reader, &access, &request(1))
            .await
            .map(drop),
        Err(StaffError::SessionRequired)
    );
    assert_eq!(
        database
            .revoke_staff_mcp_token(&reader, &access, token.token.id)
            .await,
        Err(StaffError::SessionRequired)
    );
    assert_eq!(database.mcp_policy().await.unwrap().unwrap().version, 1);

    // Another address than the allowed ones.
    run(
        &client,
        "UPDATE staff_security_settings SET allowed_networks = ARRAY['203.0.113.0/24']::CIDR[]",
    )
    .await;
    for (address, allowed) in [
        (Some("203.0.113.9"), true),
        (Some("198.51.100.1"), false),
        (None, false),
    ] {
        let reader = StaffActor::mcp(user_id, token.token.id, address.map(str::to_string));
        let access = database.staff_access(&reader).await.unwrap().unwrap();
        assert_eq!(access.address_allowed, allowed, "{address:?}");
    }
}

#[tokio::test]
async fn policy_versions_are_kept_and_never_overwrite_each_other() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (_, boss) = staff(&db, "Boss", "superadmin").await;
    let (_, moderator) = staff(&db, "Mod", "mod").await;
    let first = database.mcp_policy().await.unwrap().unwrap();
    assert_eq!(first.version, 1);

    let document = json!({"format": 1, "servers": {"player": true, "staff": true}, "rules": []});
    let replace = |base| McpPolicyChange::Replace {
        base,
        document: document.clone(),
    };
    assert_eq!(
        database
            .change_mcp_policy(&moderator, &replace(1), "x")
            .await,
        Err(StaffError::PermissionDenied)
    );
    assert_eq!(
        database.change_mcp_policy(&boss, &replace(1), " ").await,
        Err(StaffError::Invalid("reason_required"))
    );
    let second = database
        .change_mcp_policy(&boss, &replace(1), "Nothing at all")
        .await
        .unwrap();
    // Two editors who started from the same version.
    assert_eq!(
        database.change_mcp_policy(&boss, &replace(1), "Mine").await,
        Err(StaffError::Conflict("policy_changed"))
    );
    // Turning a server off needs no version.
    let off = McpPolicyChange::Switch {
        server: "player",
        on: false,
    };
    let third = database
        .change_mcp_policy(&boss, &off, "Emergency")
        .await
        .unwrap();
    assert_eq!(third.document["servers"]["player"], false);
    let restore = McpPolicyChange::Restore {
        base: third.version,
        version: first.version,
    };
    let fourth = database
        .change_mcp_policy(&boss, &restore, "Back")
        .await
        .unwrap();
    assert_eq!(fourth.document, first.document);
    assert_eq!(fourth.restored_from, Some(first.version));
    assert!(fourth.version > second.version);
    assert_eq!(
        database.mcp_policy_versions(None, 10).await.unwrap().len(),
        4
    );
    // Not even the owner of the table changes or deletes a version.
    for statement in [
        "UPDATE mcp_policy_versions SET document = '{}'",
        "DELETE FROM mcp_policy_versions",
    ] {
        client.batch_execute(statement).await.unwrap_err();
    }
}

#[tokio::test]
async fn a_merge_carries_tokens_and_calls_and_an_erasure_removes_them() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let mut universes = Vec::new();
    for name in ["Source", "Target"] {
        let id = database
            .create_universe(
                UniverseCreateInput {
                    name: name.to_string(),
                    speed: 3,
                    registration_open: true,
                    seed: Some(42),
                },
                ADMIN,
            )
            .await
            .unwrap()
            .id;
        for next in [UniverseState::Online, UniverseState::Maintenance] {
            let notice = LocalizedText::new();
            database
                .change_universe(id, UniverseChange::State { next, notice }, ADMIN)
                .await
                .unwrap();
        }
        universes.push(id);
    }
    let [source, target] = universes[..] else {
        panic!()
    };
    let user_id: i32 = client
        .query_one(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Mover', 'mover@example.test', 'x', $1) RETURNING id",
            &[&source],
        )
        .await
        .unwrap()
        .get(0);
    let token = database
        .issue_player_mcp_token(user_id, source, 0, &request(30))
        .await
        .unwrap();
    let start = McpCallStart {
        universe_id: source,
        ..call(&token, user_id)
    };
    database.begin_mcp_call(&start).await.unwrap();

    let plan = database.plan_universe_merge(source, target).await.unwrap();
    database
        .merge_universes(source, target, &plan.digest, ADMIN)
        .await
        .expect("merge");
    let held = |universe: i64| {
        let client = &client;
        async move {
            let row = client
                .query_one(
                    "SELECT (SELECT COUNT(*) FROM mcp_tokens WHERE universe_id = $1),
                            (SELECT COUNT(*) FROM mcp_calls WHERE universe_id = $1)",
                    &[&universe],
                )
                .await
                .unwrap();
            (row.get::<_, i64>(0), row.get::<_, i64>(1))
        }
    };
    assert_eq!(held(source).await, (0, 0));
    assert_eq!(held(target).await, (1, 1));
    // The merge ends sessions, and the token names a universe that is gone.
    assert!(!accepted(&database, &token).await);
    assert_eq!(
        database
            .mcp_tokens_of(None, target, user_id)
            .await
            .unwrap()
            .len(),
        1
    );

    // An erasure fills more columns, which do not matter here.
    run(
        &client,
        "ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent",
    )
    .await;
    client
        .execute(
            "UPDATE users SET privacy_erased_at = now() WHERE id = $1",
            &[&user_id],
        )
        .await
        .unwrap();
    assert_eq!(held(target).await, (0, 0));
}

#[tokio::test]
async fn calls_are_on_record_from_the_start() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let player = account(&database, "Nova").await;
    let token = issue(&database, player).await;
    let first = database
        .begin_mcp_call(&call(&token, player))
        .await
        .unwrap();
    let refused = McpCallStart {
        decision: "deny",
        reason: "no_rule".to_string(),
        rule_id: None,
        ..call(&token, player)
    };
    database.begin_mcp_call(&refused).await.unwrap();
    let search = |scope: StaffScope| {
        let database = database.clone();
        async move {
            let filter = McpCallFilter {
                limit: 10,
                ..McpCallFilter::default()
            };
            database.search_mcp_calls(&scope, &filter).await.unwrap()
        }
    };
    let calls = search(StaffScope::Everywhere).await;
    assert_eq!(calls[0].result.as_deref(), Some("refused"));
    assert_eq!((calls[1].id, &calls[1].result), (first, &None));
    database.finish_mcp_call(first, 200, 12).await.unwrap();
    let calls = search(StaffScope::Universes(vec![1])).await;
    assert_eq!(calls[1].result.as_deref(), Some("done"));
    assert!(search(StaffScope::Universes(vec![2])).await.is_empty());
    let tokens = database.mcp_tokens_of(None, 1, player).await.unwrap();
    assert_eq!(tokens[0].last_client.as_deref(), Some("Example"));
}
