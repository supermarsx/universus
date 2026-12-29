//! What the platform pages set, and that nobody overwrites what somebody else
//! changed meanwhile.

use std::collections::BTreeMap;

use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::Request;
use axum::Router;
use platform_db::{
    AccountCreateInput, AuthSessionCreateInput, Database, NotificationInput, NotifyOutcome,
    SignInProvider,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;
use tower::ServiceExt;

const KEY: &str = "resources.metal_multiplier";

struct Site {
    db: TestDatabase,
    database: Database,
    sql: Client,
    app: Router,
}

impl Site {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let database = db.database();
        Self {
            app: app_admin_api::build_router(AppState::new(database.clone())),
            database,
            sql: db.client().await,
            db,
        }
    }

    async fn player(&self, name: &str) -> i32 {
        self.database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{}@example.test", name.to_lowercase()),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap()
            .id
            .parse()
            .unwrap()
    }

    async fn staff(&self, name: &str, role: &str) -> String {
        let id = self.player(name).await;
        self.db.grant_staff_role(id, role).await;
        let session = platform_auth::generate_secure_id();
        let issue = self
            .database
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
        self.db.open_staff_session(&session).await;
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

    async fn call(&self, route: &str, token: &str, body: Value) -> (u16, Value) {
        self.call_having_seen(route, token, body, None).await
    }

    async fn call_having_seen(
        &self,
        route: &str,
        token: &str,
        body: Value,
        seen: Option<&str>,
    ) -> (u16, Value) {
        let (method, path) = route.split_once(' ').unwrap();
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"));
        if let Some(seen) = seen {
            request = request.header(platform_auth::SEEN_REVISION_HEADER, seen);
        }
        let body = if method == "GET" {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let response = self
            .app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn revision(&self, token: &str) -> String {
        let (status, answer) = self
            .call("GET /api/admin/revision", token, Value::Null)
            .await;
        assert_eq!(status, 200, "{answer}");
        answer["data"]["revision"].as_str().unwrap().to_string()
    }

    async fn text(&self, sql: &str) -> String {
        self.sql
            .query_one(&format!("SELECT ({sql})::TEXT"), &[])
            .await
            .unwrap()
            .get::<_, Option<String>>(0)
            .unwrap_or_default()
    }

    async fn run(&self, sql: &str) {
        self.sql.batch_execute(sql).await.unwrap();
    }
}

fn command(id: &str, mut body: Value) -> Value {
    body["commandId"] = format!("command-{id}").into();
    body["reason"] = "test".into();
    body
}

#[tokio::test]
async fn a_change_never_overwrites_a_later_one_unseen() {
    let site = Site::open().await;
    let (ada, bob) = (
        site.staff("Ada", "superadmin").await,
        site.staff("Bob", "superadmin").await,
    );
    let set = |id: &str, key: &str, value: &str| command(id, json!({"key": key, "value": value}));
    let patch = "PATCH /api/admin/settings";
    let value =
        format!("SELECT current_value FROM config_parameters WHERE parameter_key = '{KEY}'");

    // Both opened the page before either changed anything.
    let (seen_ada, seen_bob) = (site.revision(&ada).await, site.revision(&bob).await);
    let (status, answer) = site
        .call_having_seen(patch, &ada, set("a1", KEY, "2"), Some(&seen_ada))
        .await;
    assert_eq!(status, 200, "{answer}");
    let (status, answer) = site
        .call_having_seen(patch, &bob, set("b1", KEY, "3"), Some(&seen_bob))
        .await;
    assert_eq!(
        (status, &answer["error"]),
        (409, &json!("changed_meanwhile"))
    );
    assert_eq!(site.text(&value).await, "2");
    // Something else is no conflict.
    let other = set("b2", "resources.crystal_multiplier", "3");
    let (status, answer) = site
        .call_having_seen(patch, &bob, other, Some(&seen_bob))
        .await;
    assert_eq!(status, 200, "{answer}");
    // Having seen it, Bob may.
    let seen_bob = site.revision(&bob).await;
    let (status, answer) = site
        .call_having_seen(patch, &bob, set("b3", KEY, "3"), Some(&seen_bob))
        .await;
    assert_eq!(status, 200, "{answer}");
    // A whole category reset is a change of each of its settings.
    let reset = command("a2", json!({"category": "resources"}));
    let (status, answer) = site
        .call("POST /api/admin/settings/reset", &ada, reset)
        .await;
    assert_eq!(status, 200, "{answer}");
    let (status, _) = site
        .call_having_seen(patch, &bob, set("b4", KEY, "4"), Some(&seen_bob))
        .await;
    assert_eq!(status, 409);
    // The refusals are on record and are no changes themselves.
    let refused = "SELECT COUNT(*) FROM staff_audit_log WHERE refusal = 'changed_meanwhile'";
    assert_eq!(site.text(refused).await, "2");
    // Without a revision, as other clients do.
    let (status, _) = site.call(patch, &bob, set("b5", KEY, "4")).await;
    assert_eq!(status, 200);
    for nonsense in ["now", "9:1:", "1:2:3:4"] {
        let (status, answer) = site
            .call_having_seen(patch, &bob, set("b6", KEY, "5"), Some(nonsense))
            .await;
        assert_eq!((status, &answer["error"]), (400, &json!("revision")));
    }

    // Two at the same moment: one of them wins, however they are timed.
    for round in 0..5 {
        let (seen_ada, seen_bob) = (site.revision(&ada).await, site.revision(&bob).await);
        let (one, two) = (format!("x{round}"), format!("y{round}"));
        let (first, second) = tokio::join!(
            site.call_having_seen(patch, &ada, set(&one, KEY, "6"), Some(&seen_ada)),
            site.call_having_seen(patch, &bob, set(&two, KEY, "7"), Some(&seen_bob)),
        );
        let mut found = [first.0, second.0];
        found.sort();
        assert_eq!(found, [200, 409], "{first:?} {second:?}");
        site.call(patch, &ada, set(&format!("z{round}"), KEY, "4"))
            .await;
    }

    // Needs no right, but an open admin session and a role.
    let route = "GET /api/admin/revision";
    site.run("DELETE FROM staff_sessions").await;
    let (status, answer) = site.call(route, &ada, Value::Null).await;
    assert_eq!(
        (status, &answer["error"]),
        (403, &json!("admin_session_required"))
    );
    site.run(
        "DELETE FROM staff_role_grants WHERE user_id =
            (SELECT id FROM users WHERE username = 'Bob')",
    )
    .await;
    let (status, answer) = site.call(route, &bob, Value::Null).await;
    assert!(matches!(status, 401 | 403), "{status} {answer}");
    assert!(answer["data"].is_null());
}

#[tokio::test]
async fn notices_follow_the_channels_that_staff_allow() {
    let site = Site::open().await;
    let ada = site.staff("Ada", "superadmin").await;
    let support = site.staff("Sue", "support").await;
    let player = site.player("Pia").await;
    site.run(&format!(
        "UPDATE users SET email_verified = TRUE WHERE id = {player};
         INSERT INTO notification_preferences (user_id, notification_type_id, email_enabled)
         SELECT {player}, id, TRUE FROM notification_types WHERE type_name = 'fleet_returned'"
    ))
    .await;
    let notify = || async {
        site.database
            .create_notification(&NotificationInput::new(
                player,
                "fleet_returned",
                "Back",
                "Back",
            ))
            .await
            .unwrap()
    };
    let queued = "SELECT COUNT(*) FROM communication_outbox WHERE notice_type = 'fleet_returned'";
    assert!(matches!(notify().await, NotifyOutcome::Stored(_)));
    assert_eq!(site.text(queued).await, "1");

    let route = "PUT /api/admin/communications/kinds/fleet_returned";
    let body = |game: bool, email: bool, sms: bool| json!({"inGame": game, "email": email, "sms": sms, "reason": "test"});
    assert_eq!(
        site.call(route, &support, body(true, false, false)).await.0,
        403
    );
    let (status, answer) = site.call(route, &ada, body(true, false, false)).await;
    assert_eq!(status, 200, "{answer}");
    assert!(matches!(notify().await, NotifyOutcome::Stored(_)));
    assert_eq!(site.text(queued).await, "1");
    let (status, _) = site.call(route, &ada, body(true, false, false)).await;
    assert_eq!(status, 409);
    let (status, _) = site.call(route, &ada, body(false, true, true)).await;
    assert_eq!(status, 200);
    assert_eq!(notify().await, NotifyOutcome::Suppressed);
    assert_eq!(site.text(queued).await, "1");

    // Security messages stay where they are.
    for (kind, change) in [
        ("security_notice", body(false, true, false)),
        ("security_notice", body(true, false, false)),
        ("purchase_receipt", body(true, false, false)),
    ] {
        let route = format!("PUT /api/admin/communications/kinds/{kind}");
        let (status, answer) = site.call(&route, &ada, change).await;
        assert_eq!(
            (status, &answer["error"]),
            (409, &json!("channel_not_switchable")),
            "{kind}"
        );
    }
    let unknown = "PUT /api/admin/communications/kinds/nothing";
    assert_eq!(
        site.call(unknown, &ada, body(true, true, true)).await.0,
        404
    );

    // The switch for all game notices leaves account messages alone.
    let enabled = "SELECT string_agg(category || ':' || communication_channel_enabled(1, 'email', category), ' ' ORDER BY category)
                   FROM unnest(ARRAY['gameplay_digest', 'security', 'transactional']) AS category";
    let all = "gameplay_digest:true security:true transactional:true";
    assert_eq!(site.text(enabled).await, all);
    let email = "PUT /api/admin/communications/email";
    let off = json!({"notices": false, "reason": "test"});
    assert_eq!(site.call(email, &ada, off).await.0, 200);
    assert_eq!(
        site.text(enabled).await,
        "gameplay_digest:false security:true transactional:true"
    );
    let on = json!({"notices": true, "reason": "test"});
    assert_eq!(site.call(email, &ada, on.clone()).await.0, 200);
    assert_eq!(site.call(email, &ada, on).await.0, 409);
    assert_eq!(site.text(enabled).await, all);

    // SMS has rights of its own.
    let sms = "/api/admin/communications/sms";
    let (_, answer) = site.call(&format!("GET {sms}"), &ada, Value::Null).await;
    let mut wanted = answer["data"].clone();
    assert_eq!(wanted["enabled"], false);
    wanted["enabled"] = true.into();
    wanted["allowedPrefixes"] = json!(["+351"]);
    let mut body = wanted.clone();
    body["reason"] = "test".into();
    assert_eq!(
        site.call(&format!("PUT {sms}"), &support, body.clone())
            .await
            .0,
        403
    );
    assert_eq!(site.call(&format!("PUT {sms}"), &ada, body).await.0, 200);
    let (_, answer) = site.call(&format!("GET {sms}"), &ada, Value::Null).await;
    assert_eq!(answer["data"], wanted);
    let (_, answer) = site
        .call("GET /api/admin/communications", &ada, Value::Null)
        .await;
    assert_eq!(answer["data"]["channels"].as_array().unwrap().len(), 2);
    assert!(answer["data"]["kinds"].as_array().unwrap().len() > 10);
}

#[tokio::test]
async fn old_mail_passwords_are_erased_and_never_shown() {
    let site = Site::open().await;
    let ada = site.staff("Ada", "superadmin").await;
    let support = site.staff("Sue", "game_master").await;
    site.run(
        "UPDATE config_parameters SET current_value = 'hunter2-old'
         WHERE parameter_key IN ('notifications.smtp_password', 'notifications.ses_secret_key');
         INSERT INTO config_change_history (parameter_id, change_kind, old_value, new_value)
         SELECT parameter_id, 'set', '', 'hunter2-old' FROM config_parameters
         WHERE parameter_key = 'notifications.smtp_password'",
    )
    .await;
    let read = "GET /api/admin/settings/old-secrets";
    let erase = "POST /api/admin/settings/old-secrets/erasure";
    let reason = json!({"reason": "test"});
    let may = site.call(read, &support, Value::Null).await.0;
    assert_eq!(may, 403);
    assert_eq!(site.call(erase, &support, reason.clone()).await.0, 403);
    let (_, answer) = site.call(read, &ada, Value::Null).await;
    let filled = |answer: &Value| {
        answer["data"]["settings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|one| one["filled"] == true)
            .count()
    };
    assert_eq!(filled(&answer), 2);
    assert!(!answer.to_string().contains("hunter2"));
    let (status, answer) = site.call(erase, &ada, reason.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(
        answer["data"]["erased"],
        json!([
            "notifications.ses_secret_key",
            "notifications.smtp_password"
        ])
    );
    assert_eq!(filled(&site.call(read, &ada, Value::Null).await.1), 0);
    assert_eq!(site.call(erase, &ada, reason).await.0, 409);
    for table in [
        "config_parameters",
        "config_change_history",
        "staff_audit_log",
    ] {
        let left =
            format!("SELECT COUNT(*) FROM {table} AS line WHERE line::TEXT LIKE '%hunter2%'");
        assert_eq!(site.text(&left).await, "0", "{table}");
    }
}

#[tokio::test]
async fn staff_say_which_groups_give_which_role() {
    let site = Site::open().await;
    let ada = site.staff("Ada", "superadmin").await;
    let sue = site.staff("Sue", "game_master").await;
    let provider = |id: &str, has_groups: bool| SignInProvider {
        id: id.to_string(),
        label: id.to_uppercase(),
        has_groups,
        configured: BTreeMap::from([("mods".to_string(), "moderator".to_string())]),
    };
    site.database
        .report_sign_in_providers(&[provider("authentik", true), provider("github", false)])
        .await
        .unwrap();
    let route = "PUT /api/admin/sign-in-providers/authentik/roles";
    let body = |roles: Value| json!({"roles": roles, "reason": "test"});
    assert_eq!(site.call(route, &sue, body(json!({}))).await.0, 403);
    for (roles, code) in [
        (json!({"heads": "superadmin"}), "superadmin_from_provider"),
        (json!({"heads": "nobody"}), "unknown_role"),
        (json!({" heads": "support"}), "groups"),
        (Value::Null, "no_change"),
    ] {
        let (status, answer) = site.call(route, &ada, body(roles)).await;
        assert!([400, 409].contains(&status));
        assert_eq!(answer["error"], code);
    }
    let github = "PUT /api/admin/sign-in-providers/github/roles";
    let (_, answer) = site.call(github, &ada, body(json!({"a": "support"}))).await;
    assert_eq!(answer["error"], "provider_has_no_groups");
    let chosen = json!({"helpers": "support"});
    assert_eq!(site.call(route, &ada, body(chosen.clone())).await.0, 200);
    // A restart of the gateway keeps it, and notices what is gone.
    site.database
        .report_sign_in_providers(&[provider("authentik", true)])
        .await
        .unwrap();
    let (_, answer) = site
        .call("GET /api/admin/sign-in-providers", &ada, Value::Null)
        .await;
    let found = &answer["data"]["providers"];
    assert_eq!(found[0]["chosen"], chosen);
    assert_eq!(found[0]["configured"], json!({"mods": "moderator"}));
    assert_eq!(
        (&found[1]["id"], &found[1]["offered"]),
        (&json!("github"), &json!(false))
    );
    let map = site
        .database
        .chosen_provider_roles("authentik")
        .await
        .unwrap();
    assert_eq!(json!(map), chosen);
    assert_eq!(site.call(route, &ada, body(Value::Null)).await.0, 200);
    let map = site
        .database
        .chosen_provider_roles("authentik")
        .await
        .unwrap();
    assert_eq!(map, None);
}

#[tokio::test]
async fn branding_is_global_and_needs_a_real_superadmin() {
    let site = Site::open().await;
    let boss = site.staff("Boss", "superadmin").await;
    let other = site.staff("Second", "game_master").await;
    let set = |id: &str, key: &str, value: &str| command(id, json!({"key": key, "value": value}));
    let patch = "PATCH /api/admin/settings";
    let blank = site.database.branding().await.unwrap();
    assert_eq!(
        blank,
        json!({"name":"","logo":"","accent":"","theme":"","css":"","js":"","cache_seconds":20,"blocks":[]})
    );
    let published = json!({"id":"first","title":"Welcome","text":"Example","image":"","alt":"","action":"Open","link":"/overview","page":"*","position":"top","locale":"","start":"","end":"","enabled":true,"universe":0});
    let mut draft = published.clone();
    draft["id"] = json!("draft");
    draft["enabled"] = json!(false);
    let list = json!([published, draft]).to_string();
    assert_eq!(
        site.call(patch, &other, set("cms-deny", "content.blocks", &list))
            .await
            .0,
        403
    );
    let (status, reply) = site
        .call(patch, &boss, set("cms-apply", "content.blocks", &list))
        .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(
        site.database.branding().await.unwrap()["blocks"],
        json!([published])
    );
    assert_eq!(
        site.call(
            "POST /api/admin/settings/reset",
            &boss,
            command("cms-reset", json!({"category":"content"}))
        )
        .await
        .0,
        200
    );
    let (status, response) = site
        .call(
            "GET /api/admin/settings?category=branding",
            &boss,
            Value::Null,
        )
        .await;
    assert_eq!(status, 200, "{response}");
    assert_eq!(
        response["data"]["brandingJsAllowed"],
        platform_db::branding_js_allowed()
    );
    assert_eq!(response["data"]["settings"].as_array().unwrap().len(), 6);
    assert_eq!(
        site.call(patch, &other, set("brand-1", "branding.name", "Other"))
            .await
            .0,
        403
    );
    assert!(matches!(
        site.database
            .set_setting("branding.name", "Legacy", 1, None)
            .await,
        Err(platform_db::SettingChangeError::NotEditable)
    ));
    for (key, value) in [
        ("branding.name", "<strong>"),
        ("branding.accent", "#345"),
        ("branding.theme", "matrix-complete"),
        ("branding.logo", "https://example.test/x.jpg"),
        ("branding.css", "body{background:url(//example.test/x);}"),
    ] {
        let (status, reply) = site.call(patch, &boss, set(key, key, value)).await;
        assert_eq!(status, 400, "{reply}");
    }
    let (status, reply) = site
        .call(patch, &boss, set("brand-2", "branding.name", "Astra"))
        .await;
    assert_eq!(status, 200, "{reply}");
    let css = ".logo{color:#abcdef;}".repeat(150);
    let (status, reply) = site
        .call(patch, &boss, set("brand-3", "branding.css", &css))
        .await;
    assert_eq!(status, 200, "{reply}");
    let (status, reply) = site
        .call(patch, &boss, set("brand-4", "branding.js", "void 0"))
        .await;
    assert_eq!(
        status,
        if platform_db::branding_js_allowed() {
            200
        } else {
            400
        },
        "{reply}"
    );
    let result = site.database.branding().await.unwrap();
    assert_eq!(result["name"], "Astra");
    assert_eq!(result["css"], css);
    let (status, reply) = site
        .call(
            "POST /api/admin/settings/reset",
            &boss,
            command("brand-reset", json!({"category":"branding"})),
        )
        .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(site.database.branding().await.unwrap(), blank);
}
