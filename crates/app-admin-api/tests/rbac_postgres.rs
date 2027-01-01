//! Roles, admin sessions and the audit log, over HTTP and a real database.

use std::collections::BTreeSet;
use std::net::SocketAddr;

use app_admin_api::auth::AdminPolicy;
use app_admin_api::state::AppState;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use axum::Router;
use platform_auth::{Permission, TrustedProxies};
use platform_db::{
    AuthSessionCreateInput, Database, PrivacyAdminDecision, PrivacyAdminDecisionInput,
    PrivacyRequestCreateInput, PrivacyRequestType, StaffActor, StaffError,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;
use tower::ServiceExt;

/// The default roles as the specification lists them (RBA-002), with the SMS
/// permissions of step 47, written out so that a change of the seed data has to
/// be made here as well.
const ROLES: &[(&str, &[&str])] = &[
    ("superadmin", &["*"]),
    (
        "super_game_master",
        &[
            "staff:chat",
            "notifications:sms:read",
            "notifications:sms:write",
            "user:read",
            "user:personal",
            "user:impersonate", // Step 330 grants this only to the SGM role.
            "user:write",
            "user:ban",
            "user:tag",
            "game:config",
            "game:config:read",
            "game:config:write",
            "game:config:economy",
            "game:config:combat",
            "game:config:universe",
            "game:config:features",
            "game:events",
            "game:resources",
            "monitoring:read",
            "monitoring:write",
            "reports:read",
            "reports:write",
            "alliance:manage",
            "fleet:manage",
            "admin:manage",
            "shop:analytics",
            "shop:manage",
            "shop:config",
            "universe:manage",
            "universe:generate_bots",
            "bot:manage",
            "bot:config",
            "analytics:view",
            "analytics:export",
            "config:read",
            "config:write",
            "config:templates",
        ],
    ),
    (
        "game_master",
        &[
            "staff:chat",
            "notifications:sms:read",
            "user:read",
            "user:write",
            "user:ban",
            "user:tag",
            "game:config",
            "game:config:read",
            "game:config:economy",
            "game:config:combat",
            "game:config:universe",
            "game:config:features",
            "game:events",
            "game:resources",
            "monitoring:read",
            "reports:read",
            "alliance:manage",
            "fleet:manage",
            "shop:analytics",
            "shop:manage",
            "universe:manage",
            "analytics:view",
            "config:read",
            "config:templates",
        ],
    ),
    (
        "super_mod",
        &[
            "staff:chat",
            "user:read",
            "user:mute",
            "user:warn",
            "user:tag",
            "content:moderate",
            "reports:read",
            "reports:write",
            "monitoring:read",
            "analytics:view",
            "analytics:export",
        ],
    ),
    (
        "mod",
        &[
            "staff:chat",
            "user:read",
            "user:mute",
            "user:warn",
            "user:tag",
            "content:moderate",
            "reports:read",
            "monitoring:read",
        ],
    ),
    (
        "community_mod",
        &["staff:chat", "user:read", "user:mute", "content:moderate"],
    ),
    (
        "auditor",
        &[
            "staff:chat",
            "monitoring:read",
            "audit:read",
            "game:config:read",
            "shop:analytics",
            "analytics:view",
            "config:read",
        ],
    ),
    (
        "support",
        &[
            "staff:chat",
            "user:read",
            "user:personal",
            "user:assist",
            "reports:read",
            "tickets:manage",
            "analytics:view",
        ],
    ),
    (
        "finance",
        &[
            "staff:chat",
            "user:read",
            "payments:read",
            "payments:prices",
            "payments:refund",
            "payments:reconcile",
            "payments:retention",
            "shop:analytics",
        ],
    ),
    (
        "privacy_officer",
        &[
            "staff:chat",
            "privacy:read",
            "privacy:manage",
            "privacy:retention",
        ],
    ),
    ("ads_manager", &["staff:chat", "ads:manage", "ads:consent"]),
];

struct Account {
    id: i32,
    session: String,
    token: String,
}

struct Site {
    db: TestDatabase,
    database: Database,
    sql: Client,
    app: Router,
}

impl Site {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        Self::on(db).await
    }

    async fn on(db: TestDatabase) -> Self {
        let state =
            AppState::new(db.database()).with_proxies(TrustedProxies::parse("10.0.0.1").unwrap());
        Self {
            database: db.database(),
            sql: db.client().await,
            app: app_admin_api::build_router(state),
            db,
        }
    }

    async fn account(&self, name: &str) -> i32 {
        self.sql
            .query_one(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 VALUES ($1::TEXT, $1::TEXT || '@example.test', '!test!', 1) RETURNING id",
                &[&name],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn sign_in(&self, id: i32) -> Account {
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
        let token = platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            // The role in a token must not matter.
            "superadmin",
            Some(issue.principal.universe_id),
            &session,
            issue.principal.auth_epoch,
        )
        .unwrap();
        Account { id, session, token }
    }

    /// A staff account whose admin site is open.
    async fn staff(&self, name: &str, role: &str) -> Account {
        let id = self.account(name).await;
        self.db.grant_staff_role(id, role).await;
        let account = self.sign_in(id).await;
        self.db.open_staff_session(&account.session).await;
        account
    }

    async fn send(
        &self,
        route: &str,
        token: Option<&str>,
        body: Option<Value>,
        peer: &str,
        forwarded: Option<&str>,
    ) -> (StatusCode, Value) {
        let (method, path) = route.split_once(' ').unwrap();
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        if let Some(forwarded) = forwarded {
            request = request.header("x-forwarded-for", forwarded);
        }
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let body = body.map_or_else(Body::empty, |value| Body::from(value.to_string()));
        let mut request = request.body(body).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(peer.parse().unwrap(), 4000)));
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    async fn call(
        &self,
        route: &str,
        account: &Account,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        self.send(route, Some(&account.token), body, "192.0.2.10", None)
            .await
    }

    /// Status and error code in one, for short assertions.
    async fn answer(&self, route: &str, account: &Account, body: Option<Value>) -> String {
        let (status, body) = self.call(route, account, body).await;
        let code = body["error"].as_str().or(body["code"].as_str());
        format!("{} {}", status.as_u16(), code.unwrap_or("ok"))
    }

    async fn role_id(&self, name: &str) -> i32 {
        self.sql
            .query_one("SELECT id FROM roles WHERE name = $1", &[&name])
            .await
            .unwrap()
            .get(0)
    }

    async fn grant_id(&self, user_id: i32) -> i64 {
        self.sql
            .query_one(
                "SELECT id FROM staff_role_grants WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn count(&self, query: &str) -> i64 {
        self.sql.query_one(query, &[]).await.unwrap().get(0)
    }

    async fn grant(&self, actor: &Account, user_id: i32, role: &str) -> String {
        let body = json!({"roleId": self.role_id(role).await, "reason": "test"});
        self.answer(
            &format!("POST /api/admin/staff/{user_id}/roles"),
            actor,
            Some(body),
        )
        .await
    }

    async fn revoke(&self, actor: &Account, user_id: i32) -> String {
        let grant = self.grant_id(user_id).await;
        self.answer(
            &format!("DELETE /api/admin/staff/{user_id}/roles/{grant}"),
            actor,
            reason(),
        )
        .await
    }
}

fn reason() -> Option<Value> {
    Some(json!({"reason": "test"}))
}

fn concrete(path: &str) -> String {
    path.split('/')
        .map(|part| if part.starts_with(':') { "1" } else { part })
        .collect::<Vec<_>>()
        .join("/")
}

fn permission_routes() -> Vec<(String, Permission, bool)> {
    app_admin_api::route_policies()
        .iter()
        .filter_map(|route| match route.policy {
            AdminPolicy::Permission {
                permission,
                step_up,
                ..
            } => Some((
                format!("{} {}", route.method, concrete(route.path)),
                permission,
                step_up,
            )),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn rba_007_every_route_against_every_role() {
    let site = Site::open().await;
    let player_id = site.account("Player").await;
    let player = site.sign_in(player_id).await;
    let routes = permission_routes();
    assert!(routes.len() > 35, "{}", routes.len());
    for (route, _, _) in &routes {
        let (anonymous, _) = site.send(route, None, None, "192.0.2.10", None).await;
        assert_eq!(anonymous, StatusCode::UNAUTHORIZED, "{route}");
        assert_eq!(
            site.answer(route, &player, None).await,
            "403 permission_denied",
            "{route}"
        );
    }
    let mut checked = 0;
    for (role, held) in ROLES {
        let account = site.staff(&format!("Staff_{role}"), role).await;
        let (status, state) = site.call("GET /api/admin/session", &account, None).await;
        assert_eq!(status, StatusCode::OK);
        let review = &state["data"]["review"];
        assert_eq!(review["userId"], account.id);
        assert_eq!(review["universeId"], 1);
        assert_eq!(review["player"], Permission::UserRead.granted_by(held));
        assert_eq!(review["chat"], Permission::ContentModerate.granted_by(held));
        for (route, permission, _) in &routes {
            let answer = site.answer(route, &account, None).await;
            if permission.granted_by(held) {
                assert!(
                    !answer.starts_with("401") && !answer.starts_with("403"),
                    "{role} is refused {route}: {answer}"
                );
                assert!(!answer.starts_with("50"), "{role} {route}: {answer}");
            } else {
                assert_eq!(answer, "403 permission_denied", "{role} {route}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, routes.len() * ROLES.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn rba_002_the_seeded_roles_and_permissions_are_the_specified_ones() {
    let site = Site::open().await;
    let known: BTreeSet<String> = site
        .sql
        .query("SELECT name FROM permissions WHERE name <> '*'", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let declared: BTreeSet<String> = Permission::ALL
        .iter()
        .map(|permission| permission.to_string())
        .collect();
    assert_eq!(known, declared);
    let roles = site.database.list_staff_roles().await.unwrap();
    assert_eq!(roles.len(), ROLES.len());
    for (name, expected) in ROLES {
        let role = roles.iter().find(|role| role.name == *name).unwrap();
        assert!(role.is_default, "{name}");
        let held: BTreeSet<&str> = role.permissions.iter().map(String::as_str).collect();
        if *name == "superadmin" {
            assert!(held.contains("*"));
        } else {
            assert_eq!(held, expected.iter().copied().collect(), "{name}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_old_flag_opens_nothing_and_cannot_be_set() {
    let site = Site::open().await;
    let id: i32 = site
        .sql
        .query_one(
            "INSERT INTO users (username, email, password_hash, universe_id, is_admin)
             VALUES ('Flagged', 'flagged@example.test', '!test!', 1, TRUE) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    site.sql
        .execute("UPDATE users SET is_admin = TRUE WHERE id = $1", &[&id])
        .await
        .unwrap();
    assert_eq!(
        site.count("SELECT COUNT(*) FROM users WHERE is_admin")
            .await,
        0
    );
    let account = site.sign_in(id).await;
    for (route, _, _) in permission_routes() {
        assert_eq!(
            site.answer(&route, &account, None).await,
            "403 permission_denied",
            "{route}"
        );
    }
    for route in ["GET /api/admin/session", "POST /api/admin/session"] {
        assert_eq!(
            site.answer(route, &account, None).await,
            "403 permission_denied"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rba_006_a_removed_permission_role_or_account_counts_from_the_next_request() {
    let site = Site::open().await;
    let owner = site.staff("Owner", "superadmin").await;
    let role = |permissions: &[&str]| {
        Some(
            json!({"name": "watcher", "description": null, "permissions": permissions, "reason": "test"}),
        )
    };
    let (status, created) = site
        .call(
            "POST /api/admin/roles",
            &owner,
            role(&["monitoring:read", "audit:read"]),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let role_id = created["data"]["id"].as_i64().unwrap();
    let watcher = site.staff("Watcher", "watcher").await;
    let audit = "GET /api/admin/audit";
    assert_eq!(site.answer(audit, &watcher, None).await, "200 ok");

    let path = format!("/api/admin/roles/{role_id}");
    assert_eq!(
        site.answer(&format!("PUT {path}"), &owner, role(&["monitoring:read"]))
            .await,
        "200 ok"
    );
    assert_eq!(
        site.answer(audit, &watcher, None).await,
        "403 permission_denied"
    );
    assert_eq!(
        site.answer("GET /api/admin/dashboard", &watcher, None)
            .await,
        "200 ok"
    );

    assert_eq!(
        site.answer(&format!("DELETE {path}"), &owner, reason())
            .await,
        "409 role_in_use"
    );
    assert_eq!(site.revoke(&owner, watcher.id).await, "200 ok");
    assert_eq!(
        site.answer("GET /api/admin/dashboard", &watcher, None)
            .await,
        "403 permission_denied"
    );
    assert_eq!(
        site.answer(&format!("DELETE {path}"), &owner, reason())
            .await,
        "200 ok"
    );

    let auditor = site.staff("Auditor", "auditor").await;
    assert_eq!(site.answer(audit, &auditor, None).await, "200 ok");
    site.sql
        .execute(
            "UPDATE users SET is_banned = TRUE WHERE id = $1",
            &[&auditor.id],
        )
        .await
        .unwrap();
    assert_eq!(site.answer(audit, &auditor, None).await, "401 Unauthorized");
}

#[tokio::test(flavor = "multi_thread")]
async fn rba_004_nobody_grants_what_they_lack_or_raises_themselves() {
    let site = Site::open().await;
    let owner = site.staff("Owner", "superadmin").await;
    let boss = site.staff("Boss", "super_game_master").await;
    let target = site.account("Target").await;

    // Directly.
    for role in [
        "superadmin",
        "finance",
        "auditor",
        "privacy_officer",
        "super_mod",
    ] {
        assert_eq!(
            site.grant(&boss, target, role).await,
            "403 permission_not_held",
            "{role}"
        );
    }
    assert_eq!(
        site.grant(&boss, boss.id, "game_master").await,
        "403 own_account"
    );
    assert_eq!(
        site.grant(&owner, owner.id, "finance").await,
        "403 own_account"
    );
    assert_eq!(site.grant(&boss, target, "game_master").await, "200 ok");
    assert_eq!(
        site.grant(&boss, target, "game_master").await,
        "409 role_already_held"
    );

    // Through a custom role.
    let role = |permissions: &[&str]| {
        Some(json!({"name": "helper", "permissions": permissions, "reason": "test"}))
    };
    let roles = "POST /api/admin/roles";
    assert_eq!(
        site.answer(roles, &boss, role(&["user:read", "payments:refund"]))
            .await,
        "403 permission_not_held"
    );
    for invented in ["*", "user:*", "nothing:at_all"] {
        assert_eq!(
            site.answer(roles, &owner, role(&[invented])).await,
            "400 unknown_permission",
            "{invented}"
        );
    }
    let (_, created) = site.call(roles, &boss, role(&["user:read"])).await;
    let helper = format!("PUT /api/admin/roles/{}", created["data"]["id"]);
    assert_eq!(
        site.answer(&helper, &boss, role(&["user:read", "audit:read"]))
            .await,
        "403 permission_not_held"
    );
    // A role that has grown beyond a person cannot be changed by them either.
    assert_eq!(
        site.answer(&helper, &owner, role(&["user:read", "audit:read"]))
            .await,
        "200 ok"
    );
    assert_eq!(
        site.answer(&helper, &boss, role(&["user:read"])).await,
        "403 permission_not_held"
    );
    assert_eq!(
        site.grant(&boss, target, "helper").await,
        "403 permission_not_held"
    );
    let default_role = format!("PUT /api/admin/roles/{}", site.role_id("mod").await);
    assert_eq!(
        site.answer(&default_role, &owner, role(&["user:read"]))
            .await,
        "409 default_role"
    );

    // Against somebody above.
    assert_eq!(
        site.revoke(&boss, owner.id).await,
        "403 permission_not_held"
    );
    assert_eq!(
        site.answer(
            &format!("POST /api/admin/staff/{}/activation-code", owner.id),
            &boss,
            reason()
        )
        .await,
        "403 permission_not_held"
    );
    // Without the right to manage staff.
    let junior = site.staff("Junior", "game_master").await;
    assert_eq!(
        site.grant(&junior, target, "mod").await,
        "403 permission_denied"
    );
    assert_eq!(
        site.count("SELECT COUNT(*) FROM staff_role_grants WHERE reason = 'test' AND granted_by IS NOT NULL")
            .await,
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limited_role_cannot_be_passed_on_without_its_limits() {
    let site = Site::open().await;
    site.staff("Owner", "superadmin").await;
    site.sql
        .batch_execute(
            "INSERT INTO universes (id, name, speed, registration_open)
             VALUES (2, 'Second', 1, TRUE) ON CONFLICT DO NOTHING",
        )
        .await
        .unwrap();
    let boss_id = site.account("Boss").await;
    site.sql
        .execute(
            "INSERT INTO staff_role_grants (user_id, role_id, universe_id, expires_at, reason)
             SELECT $1, id, 1, now() + interval '1 day', 'test'
             FROM roles WHERE name = 'super_game_master'",
            &[&boss_id],
        )
        .await
        .unwrap();
    let boss = site.sign_in(boss_id).await;
    site.db.open_staff_session(&boss.session).await;
    let target = site.account("Target").await;
    let now = site.count("SELECT EXTRACT(EPOCH FROM now())::BIGINT").await;
    let route = format!("POST /api/admin/staff/{target}/roles");
    let game_master = site.role_id("game_master").await;
    let hour = now + 3600;
    let week = now + 7 * 86_400;
    for (universe, until, expected) in [
        (None, None, "403 permission_denied"),
        (None, Some(hour), "403 permission_denied"),
        (Some(2), Some(hour), "403 permission_denied"),
        (Some(1), None, "403 permission_not_held"),
        (Some(1), Some(week), "403 permission_not_held"),
        (Some(1), Some(now - 60), "400 expires_at"),
        (Some(1), Some(hour), "200 ok"),
    ] {
        let body = json!({"roleId": game_master, "universeId": universe,
                          "expiresAtUnix": until, "reason": "test"});
        assert_eq!(
            site.answer(&route, &boss, Some(body)).await,
            expected,
            "{universe:?} {until:?}"
        );
    }
    // A role is not limited, so changing one needs an unlimited permission.
    assert_eq!(
        site.answer(
            "POST /api/admin/roles",
            &boss,
            Some(json!({"name": "helper", "permissions": ["user:read"], "reason": "test"}))
        )
        .await,
        "403 permission_denied"
    );
}

/// A site whose database asks `clock.hands` for the time. The real clock steps
/// back now and then, by 2 ms and more, so an end set to its `now()` can lie in
/// the future again when the next request looks.
async fn site_with_a_clock() -> Site {
    let db = TestDatabase::create().await;
    db.client()
        .await
        .batch_execute(&format!(
            "CREATE SCHEMA clock;
             CREATE TABLE clock.hands (
                 stands_at TIMESTAMPTZ, leap INTERVAL NOT NULL DEFAULT '0');
             INSERT INTO clock.hands DEFAULT VALUES;
             -- Constant in a transaction, as the real one. With a leap, about
             -- half of all transactions see a clock that was set back.
             CREATE FUNCTION clock.now() RETURNS TIMESTAMPTZ LANGUAGE sql STABLE AS $$
                 SELECT COALESCE(stands_at, pg_catalog.now())
                        - leap * (EXTRACT(MICROSECONDS FROM pg_catalog.now())::BIGINT % 2)
                 FROM clock.hands $$;
             GRANT USAGE ON SCHEMA clock TO PUBLIC;
             GRANT SELECT ON clock.hands TO PUBLIC;
             ALTER DATABASE \"{}\" SET search_path = clock, pg_catalog, public",
            db.name()
        ))
        .await
        .unwrap();
    Site::on(db).await
}

/// Stops the clock and lets every limited role end `ends_in` later.
async fn end_roles(site: &Site, ends_in: &str) {
    site.sql
        .batch_execute(&format!(
            "UPDATE clock.hands SET stands_at = pg_catalog.now();
             ALTER TABLE staff_role_grants DISABLE TRIGGER staff_role_grants_check;
             UPDATE staff_role_grants
             SET expires_at = (SELECT stands_at FROM clock.hands) + INTERVAL '{ends_in}'
             WHERE expires_at IS NOT NULL;
             ALTER TABLE staff_role_grants ENABLE TRIGGER staff_role_grants_check"
        ))
        .await
        .unwrap();
}

async fn limited_boss(site: &Site) -> Account {
    site.staff("Owner", "superadmin").await;
    let id = site.account("Boss").await;
    site.sql
        .execute(
            "INSERT INTO staff_role_grants (user_id, role_id, universe_id, expires_at, reason)
             SELECT $1, id, 1, now() + interval '1 day', 'test'
             FROM roles WHERE name = 'super_game_master'",
            &[&id],
        )
        .await
        .unwrap();
    let boss = site.sign_in(id).await;
    site.db.open_staff_session(&boss.session).await;
    boss
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_ends_at_its_moment_and_not_a_microsecond_later() {
    let site = site_with_a_clock().await;
    let boss = limited_boss(&site).await;
    for (ends_in, expected) in [
        ("1 microsecond", "200 ok"),
        ("0", "403 permission_denied"),
        ("-1 microsecond", "403 permission_denied"),
    ] {
        end_roles(&site, ends_in).await;
        assert_eq!(
            site.answer("GET /api/admin/users", &boss, None).await,
            expected,
            "{ends_in}"
        );
    }
}

/// Whatever the clock does, one request sees one moment: roles and permissions
/// are both there or both gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_decides_once_whether_a_role_has_ended() {
    let site = site_with_a_clock().await;
    let boss = limited_boss(&site).await;
    let actor = StaffActor::session(boss.id, &boss.session, None);
    for leap in ["1 ms", "10 ms", "100 ms", "1 s"] {
        end_roles(&site, "0").await;
        site.sql
            .batch_execute(&format!(
                "UPDATE clock.hands SET leap = INTERVAL '{leap}',
                        stands_at = stands_at + INTERVAL '{leap}' / 2"
            ))
            .await
            .unwrap();
        let mut seen = [0, 0];
        for _ in 0..500 {
            let access = site.database.staff_access(&actor).await.unwrap().unwrap();
            assert_eq!(
                access.roles.is_empty(),
                !access.is_staff(),
                "{leap}: {access:?}"
            );
            seen[usize::from(access.is_staff())] += 1;
        }
        assert!(seen.iter().all(|times| *times > 50), "{leap}: {seen:?}");
    }
}

/// The check at the door is not enough: the change itself looks again.
#[tokio::test(flavor = "multi_thread")]
async fn a_role_that_ends_during_a_request_changes_nothing() {
    let site = site_with_a_clock().await;
    let boss = limited_boss(&site).await;
    let target = site.account("Target").await;
    let game_master = site.role_id("game_master").await;
    end_roles(&site, "1 hour").await;
    let until = site
        .count("SELECT EXTRACT(EPOCH FROM stands_at)::BIGINT + 1800 FROM clock.hands")
        .await;
    let body = json!({"roleId": game_master, "universeId": 1, "expiresAtUnix": until,
                      "reason": "test"})
    .to_string();
    for (passes, expected) in [("2 hours", StatusCode::FORBIDDEN), ("0", StatusCode::OK)] {
        site.sql
            .batch_execute("UPDATE clock.hands SET stands_at = pg_catalog.now()")
            .await
            .unwrap();
        let (mut sender, stream) = Body::channel();
        let mut request = Request::builder()
            .method("POST")
            .uri(format!("/api/admin/staff/{target}/roles"))
            .header("authorization", format!("Bearer {}", boss.token))
            .header("content-type", "application/json")
            .body(stream)
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([192, 0, 2, 10], 4000))));
        let answer = tokio::spawn(site.app.clone().oneshot(request));
        // The body is asked for only after the door has opened.
        std::future::poll_fn(|context| sender.poll_ready(context))
            .await
            .unwrap();
        site.sql
            .batch_execute(&format!(
                "UPDATE clock.hands SET stands_at = stands_at + INTERVAL '{passes}'"
            ))
            .await
            .unwrap();
        sender.send_data(body.clone().into()).await.unwrap();
        drop(sender);
        assert_eq!(
            answer.await.unwrap().unwrap().status(),
            expected,
            "{passes}"
        );
        let given = format!("SELECT COUNT(*) FROM staff_role_grants WHERE user_id = {target}");
        assert_eq!(
            site.count(&given).await,
            i64::from(expected == StatusCode::OK)
        );
    }
}

#[tokio::test]
async fn player_pages_keep_personal_sort_private_and_use_an_id_tie_breaker() {
    let site = Site::open().await;
    let staff = site.staff("Zeta", "mod").await;
    let a = site.account("Ada").await;
    let b = site.account("Beryl").await;
    site.sql
        .execute(
            "INSERT INTO player_scores (user_id,total_score) VALUES ($1,10),($2,20)
         ON CONFLICT (user_id) DO UPDATE SET total_score=EXCLUDED.total_score",
            &[&a, &b],
        )
        .await
        .unwrap();
    for (query, expected, rank) in [
        ("sort=leaderboard", b, 1),
        ("sort=leaderboard&direction=desc", a, 2),
        ("search=Ada", a, 2),
    ] {
        let path = format!("GET /api/admin/users?{query}&limit=1");
        let (status, body) = site.call(&path, &staff, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let row = &body["data"]["players"][0];
        assert_eq!(row["id"], expected, "{body}");
        assert_eq!(row["leaderboardRank"], rank, "{body}");
    }
    for (query, expected) in [
        ("sort=inactivity", StatusCode::FORBIDDEN),
        ("inactivity=long", StatusCode::FORBIDDEN),
        ("sort=email", StatusCode::BAD_REQUEST),
        ("direction=reverse", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(
            site.call(&format!("GET /api/admin/users?{query}"), &staff, None)
                .await
                .0,
            expected
        );
    }
    for (query, first, key) in [
        (String::new(), staff.id, staff.id.to_string()),
        ("sort=username".to_string(), a, "616461".to_string()),
        (
            "sort=warnings&direction=desc".to_string(),
            b,
            "0".to_string(),
        ),
        (
            format!("sort=warnings&direction=desc&afterId={b}"),
            a,
            "0".to_string(),
        ),
    ] {
        let route = format!("GET /api/admin/users?limit=1&{query}");
        let (status, body) = site.call(&route, &staff, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let rows = body["data"]["players"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], first);
        assert_eq!(rows[0]["sortKey"], key);
        assert!(rows[0]["inactivity"].is_null());
        assert!(rows[0]["online"].is_null());
        assert!(rows[0]["lastSeenAtUnix"].is_null());
    }
    let boss = site.staff("Boss", "superadmin").await;
    let player = site.sign_in(a).await;
    let route = format!("GET /api/admin/users/{a}");
    // Give each pipelined list a distinct signature, including an empty fleet
    // slot between the building and the case. Keep a second player's rows nearby.
    site.sql
        .batch_execute(&format!(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             VALUES ({a}, 1, 'Talos', 1, 1, 1), ({b}, 1, 'Elsewhere', 1, 1, 2);
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, user_id, universe_id, 'Luna', 5000, 1 FROM planets WHERE user_id = {a};
             INSERT INTO account_suspensions (user_id, reason, suspended_by, is_active)
             VALUES ({a}, 'Past suspension', {moderator}, FALSE);
             INSERT INTO user_blocks (user_id, block_type, reason)
             VALUES ({a}, 'warning', 'First warning'), ({a}, 'warning', 'Second warning'),
                    ({b}, 'warning', 'Other account');
             INSERT INTO chat_restrictions (user_id, restriction_type, reason, restricted_by)
             VALUES ({a}, 'mute', 'Chat timeout', {moderator});
             INSERT INTO construction_queue (planet_id, building_type, level, status, end_time,
                                             metal_cost, crystal_cost, deuterium_cost)
             SELECT id, 'metal_mine', 2, 'queued', now() + interval '1 hour', 0, 0, 0
             FROM planets WHERE user_id = {a};
             INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
             VALUES (1, 'player_name', {a}, {a});",
            moderator = staff.id
        ))
        .await
        .unwrap();
    let (status, body) = site.call(&route, &staff, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let detail = &body["data"];
    assert_eq!(detail["id"], a);
    assert_eq!(detail["planets"].as_array().unwrap().len(), 1);
    let home = &detail["planets"][0];
    assert_eq!(home["name"], "Talos");
    assert!(home.get("user_id").is_none() && home.get("visual_seed").is_none());
    assert_eq!(detail["moons"][0]["name"], "Luna");
    assert_eq!(detail["moons"][0]["planet_id"], home["id"]);
    assert_eq!(detail["bans"][0]["reason"], "Past suspension");
    assert_eq!(detail["warningList"].as_array().unwrap().len(), 2);
    assert_eq!(detail["warningList"][0]["reason"], "Second warning");
    assert_eq!(detail["warningList"][1]["reason"], "First warning");
    assert_eq!(detail["mutes"][0]["reason"], "Chat timeout");
    assert_eq!(detail["orders"][0]["item"], "metal_mine");
    assert_eq!(detail["orders"][0]["planetId"], home["id"]);
    assert_eq!(detail["fleets"], json!([]));
    assert_eq!(detail["cases"][0]["subjectKind"], "player_name");
    for key in [
        "personal",
        "darkMatterLedger",
        "online",
        "lastSeenAtUnix",
        "inactivity",
    ] {
        assert!(detail[key].is_null(), "{key}");
    }
    assert!(!detail.to_string().contains("@example.test"));
    for expected in [true, false] {
        let (status, body) = site.call(&route, &boss, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["personal"]["email"], "Ada@example.test");
        assert!(body["data"]["darkMatterLedger"].is_array());
        for key in [
            "planets",
            "moons",
            "bans",
            "warningList",
            "mutes",
            "orders",
            "fleets",
            "cases",
        ] {
            assert_eq!(body["data"][key], detail[key], "{key}");
        }
        assert_eq!(body["data"]["online"], expected, "{body}");
        assert!(body["data"]["lastSeenAtUnix"].is_number());
        if !expected {
            site.database
                .record_player_input(a, &player.session)
                .await
                .unwrap();
            let (_, active) = site.call(&route, &boss, None).await;
            assert_eq!(active["data"]["online"], true);
            assert!(
                active["data"]["lastSeenAtUnix"].as_i64() > body["data"]["lastSeenAtUnix"].as_i64()
            );
            break;
        }
        site.sql
            .execute(
                "UPDATE users SET last_login=now()-interval '6 minutes' WHERE id=$1",
                &[&a],
            )
            .await
            .unwrap();
        site.sql
            .execute(
                "UPDATE auth_sessions SET created_at=now()-interval '6 minutes', last_used_at=now() WHERE user_id=$1",
                &[&a],
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "100,000-player PostgreSQL scale check, run explicitly with --ignored --nocapture"]
async fn player_pages_at_100000_accounts() {
    let site = Site::open().await;
    let staff = site.staff("Owner", "superadmin").await;
    site.sql.batch_execute(
        "UPDATE config_parameters SET current_value = 'true' WHERE parameter_key = 'auth.inactivity_enabled';
         INSERT INTO universes (name, speed, registration_open) VALUES ('Far', 1, TRUE);
         INSERT INTO users (username, email, password_hash, universe_id, created_at, is_banned, vacation_mode)
         SELECT 'Pilot' || n, n || '@example.test', '!test!',
            CASE WHEN n % 3 = 0 THEN (SELECT id FROM universes WHERE name = 'Far') ELSE 1 END,
            now() - (n % 365) * interval '1 day', n % 91 = 0, n % 19 = 0
         FROM generate_series(1, 100000) n;
         INSERT INTO player_scores (user_id, total_score)
         SELECT id, id % 1200 FROM users WHERE id % 20 <> 0
         ON CONFLICT (user_id) DO UPDATE SET total_score = excluded.total_score;
         INSERT INTO user_blocks (user_id, block_type, reason)
         SELECT id, 'warning', 'test' FROM users WHERE id % 25 = 0;
         INSERT INTO alliances (name, tag, founder_id, universe_id)
         SELECT 'Group' || id, 'G' || id, id, universe_id FROM users WHERE id % 1000 = 0;
         UPDATE users SET alliance_id = a.id FROM alliances a
         WHERE users.id BETWEEN a.founder_id AND a.founder_id + 100 AND users.universe_id = a.universe_id;
         ANALYZE users; ANALYZE alliances; ANALYZE player_scores; ANALYZE user_blocks;"
    ).await.unwrap();
    for sort in [
        "id",
        "username",
        "universe",
        "leaderboard",
        "alliance",
        "score",
        "registered",
        "state",
        "warnings",
        "vacation",
        "inactivity",
    ] {
        for direction in ["asc", "desc"] {
            let mut cursor = String::new();
            let mut previous = None;
            for page in 1..=2 {
                let query = format!(
                    "GET /api/admin/users?sort={sort}&direction={direction}&limit=50{cursor}"
                );
                let started = std::time::Instant::now();
                let (status, body) = site.call(&query, &staff, None).await;
                eprintln!("{sort} {direction} page {page}: {:?}", started.elapsed());
                assert_eq!(status, StatusCode::OK, "{body}");
                let rows = body["data"]["players"].as_array().unwrap();
                assert_eq!(rows.len(), 50);
                for row in rows {
                    let id = row["id"].as_i64().unwrap();
                    let key = row["sortKey"].as_str().unwrap();
                    if sort == "inactivity" {
                        assert_eq!(
                            key,
                            match row["inactivity"].as_str() {
                                None => "0",
                                Some("warning") => "1",
                                Some("inactive") => "2",
                                Some("long") => "3",
                                _ => panic!("unexpected review state {row}"),
                            }
                        );
                    }
                    let current = if matches!(sort, "username" | "alliance") {
                        (key.to_string(), 0, id)
                    } else {
                        (String::new(), key.parse::<i64>().unwrap(), id)
                    };
                    if let Some(last) = previous {
                        assert!(
                            if direction == "desc" {
                                last > current
                            } else {
                                last < current
                            },
                            "{sort} {direction} {current:?}"
                        );
                    }
                    previous = Some(current);
                    cursor = format!("&afterId={id}");
                }
            }
        }
    }
    for (query, expected) in [
        ("afterId=90000&limit=50", None),
        ("inactivity=warning&limit=50", Some("warning")),
        ("inactivity=inactive&limit=50", Some("inactive")),
        ("inactivity=long&limit=50", Some("long")),
    ] {
        let started = std::time::Instant::now();
        let (status, body) = site
            .call(&format!("GET /api/admin/users?{query}"), &staff, None)
            .await;
        eprintln!("{query}: {:?}", started.elapsed());
        assert_eq!(status, StatusCode::OK, "{body}");
        let rows = body["data"]["players"].as_array().unwrap();
        assert_eq!(rows.len(), 50);
        for row in rows {
            if expected.is_some() {
                assert_eq!(row["inactivity"].as_str(), expected);
            } else {
                assert!(row["id"].as_i64().unwrap() > 90000);
            }
        }
    }
}

/// Ends at the real clock. An answer may only be "yes" if the clock of the
/// database went back in that very round, by its own numbers.
#[tokio::test(flavor = "multi_thread")]
async fn an_ended_role_opens_nothing_at_the_real_clock() {
    let site = Site::open().await;
    let boss = limited_boss(&site).await;
    for round in 0..50 {
        site.sql
            .batch_execute(
                "ALTER TABLE staff_role_grants DISABLE TRIGGER staff_role_grants_check;
                 UPDATE staff_role_grants SET expires_at = now() WHERE expires_at IS NOT NULL;
                 ALTER TABLE staff_role_grants ENABLE TRIGGER staff_role_grants_check",
            )
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let answer = site.answer("GET /api/admin/users", &boss, None).await;
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        let past: f64 = site
            .sql
            .query_one(
                "SELECT EXTRACT(EPOCH FROM clock_timestamp() - MAX(expires_at))::FLOAT8 * 1000
                 FROM staff_role_grants",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        assert!(
            answer == "403 permission_denied" || past < elapsed,
            "round {round}: {answer}; by a steady clock at least {elapsed:.3} ms after the end, by \
             the database clock {past:.3} ms"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rba_005_the_last_superadmin_stays() {
    let site = Site::open().await;
    let owner = site.staff("Owner", "superadmin").await;
    assert_eq!(site.revoke(&owner, owner.id).await, "409 last_superadmin");
    for change in [
        "UPDATE users SET is_banned = TRUE",
        "UPDATE users SET privacy_restriction_active = TRUE",
        "UPDATE users SET privacy_erasure_pending = TRUE",
        "DELETE FROM staff_role_grants",
        "DELETE FROM users",
    ] {
        let error = site.sql.batch_execute(change).await.unwrap_err();
        assert_eq!(error.code().unwrap().code(), "UV001", "{change}");
    }
    assert!(site
        .sql
        .batch_execute("DELETE FROM roles WHERE name = 'superadmin'")
        .await
        .is_err());

    // Each removes the other at the same time, and in the second half each
    // leaves at the same time.
    let mut first = owner;
    for round in 0..12 {
        let second = site.staff(&format!("Second{round}"), "superadmin").await;
        let (one, two) = if round % 2 == 0 {
            tokio::join!(
                site.revoke(&first, second.id),
                site.revoke(&second, first.id)
            )
        } else {
            tokio::join!(
                site.revoke(&first, first.id),
                site.revoke(&second, second.id)
            )
        };
        let answers = [one.as_str(), two.as_str()];
        assert_eq!(
            answers.iter().filter(|answer| **answer == "200 ok").count(),
            1,
            "{answers:?}"
        );
        assert_eq!(
            site.count("SELECT COUNT(*) FROM users WHERE is_admin")
                .await,
            1
        );
        let first_stays: bool = site
            .sql
            .query_one("SELECT is_admin FROM users WHERE id = $1", &[&first.id])
            .await
            .unwrap()
            .get(0);
        if !first_stays {
            first = second;
        }
    }

    // Two bans at the same time, past the API.
    for round in 0..8 {
        let second = site.staff(&format!("Banned{round}"), "superadmin").await;
        let other = site.db.client().await;
        let ban = "UPDATE users SET is_banned = TRUE WHERE id = $1";
        let ban_id = |client, id| async move { Client::execute(client, ban, &[&id]).await };
        let (one, two) = tokio::join!(ban_id(&site.sql, first.id), ban_id(&other, second.id));
        assert_eq!(
            usize::from(one.is_ok()) + usize::from(two.is_ok()),
            1,
            "{one:?} {two:?}"
        );
        if one.is_ok() {
            first = second;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn adm_007_without_an_approved_second_factor_only_enrolment_opens() {
    let site = Site::open().await;
    site.staff("Owner", "superadmin").await;
    let id = site.account("Newcomer").await;
    assert_eq!(
        site.database
            .host_issue_activation_code("Newcomer")
            .await
            .unwrap_err()
            .code(),
        "not_found",
        "a player gets no code"
    );
    let code = site
        .database
        .host_make_superadmin("newcomer")
        .await
        .unwrap();
    let account = site.sign_in(id).await;
    let refused_everywhere = |expected: &'static str| {
        let (site, account) = (&site, &account);
        async move {
            for (route, _, _) in permission_routes() {
                assert_eq!(
                    site.answer(&route, account, None).await,
                    expected,
                    "{route}"
                );
            }
            let (status, state) = site.call("GET /api/admin/session", account, None).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(state["data"]["open"], false);
            assert_eq!(state["data"]["permissions"], json!([]));
            assert!(state["data"]["review"].is_null());
            assert_eq!(
                format!("403 {}", state["data"]["nextStep"].as_str().unwrap()),
                expected
            );
        }
    };
    let open = "POST /api/admin/session";
    let activate = "POST /api/admin/session/activation";
    let body = |code: &str| Some(json!({ "code": code }));

    refused_everywhere("403 second_factor_enrolment_required").await;
    assert_eq!(
        site.answer(open, &account, None).await,
        "403 second_factor_enrolment_required"
    );
    // The code alone is no factor, and is not used up by the attempt.
    assert_eq!(
        site.answer(activate, &account, body(&code)).await,
        "409 activation_code_invalid"
    );

    let enrol = "INSERT INTO auth_second_factors
            (user_id, secret_key_id, secret_nonce, secret_ciphertext, confirmed_at)
         VALUES ($1, 'test', decode(repeat('00', 12), 'hex'), decode(repeat('00', 36), 'hex'), now())";
    site.sql.execute(enrol, &[&id]).await.unwrap();
    refused_everywhere("403 activation_code_required").await;
    assert_eq!(
        site.answer(activate, &account, body(&code)).await,
        "409 activation_code_invalid",
        "the factor was not used in this session"
    );
    let verify = "UPDATE auth_sessions SET second_factor_at = now() WHERE session_id = $1";
    site.sql.execute(verify, &[&account.session]).await.unwrap();
    assert_eq!(
        site.answer(activate, &account, body("wrong")).await,
        "409 activation_code_invalid"
    );
    assert_eq!(site.answer(activate, &account, body(&code)).await, "200 ok");
    refused_everywhere("403 admin_session_required").await;
    assert_eq!(site.answer(open, &account, None).await, "200 ok");
    assert_eq!(
        site.answer("GET /api/admin/roles", &account, None).await,
        "200 ok"
    );
    assert_eq!(
        site.answer(activate, &account, body(&code)).await,
        "409 activation_code_invalid",
        "a code works once"
    );

    // A new factor, for example of somebody who knows the password, needs a
    // new code.
    site.sql
        .execute("DELETE FROM auth_second_factors WHERE user_id = $1", &[&id])
        .await
        .unwrap();
    refused_everywhere("403 second_factor_enrolment_required").await;
    site.sql.execute(enrol, &[&id]).await.unwrap();
    site.sql.execute(verify, &[&account.session]).await.unwrap();
    refused_everywhere("403 activation_code_required").await;

    // The database functions check it again, for requests already past the guard.
    let actor = StaffActor::session(id, &account.session, None);
    let settings = site.database.staff_security_settings().await.unwrap();
    assert_eq!(
        site.database
            .set_staff_security_settings(&actor, &settings, "test")
            .await
            .unwrap_err(),
        StaffError::SessionRequired
    );

    // Neither code nor its digest is in the log.
    let log: String = site
        .sql
        .query_one(
            "SELECT COALESCE(string_agg(log::TEXT, ''), '') FROM staff_audit_log AS log",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(!log.contains(&code));
    assert!(log.contains("staff.role_granted") && log.contains("host"));

    let next = site
        .database
        .host_reset_second_factor("Newcomer")
        .await
        .unwrap();
    assert_ne!(next, code);
    assert_eq!(
        site.answer("GET /api/admin/session", &account, None).await,
        "401 Unauthorized",
        "a reset ends the sessions"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn adm_008_and_009_sessions_end_and_destructive_actions_need_a_recent_proof() {
    let site = Site::open().await;
    let owner = site.staff("Owner", "superadmin").await;
    let read = "GET /api/admin/roles";
    let age = |change: &'static str| {
        let (sql, session) = (&site.sql, &owner.session);
        async move { sql.execute(change, &[session]).await.unwrap() }
    };

    age(
        "UPDATE auth_sessions SET authenticated_at = now() - interval '301 seconds'
         WHERE session_id = $1",
    )
    .await;
    for (route, _, step_up) in permission_routes() {
        let answer = site.answer(&route, &owner, None).await;
        assert_eq!(
            answer == "403 step_up_required",
            step_up,
            "{route}: {answer}"
        );
    }
    // The password alone does not renew the proof.
    age("UPDATE auth_sessions SET authenticated_at = now(),
                second_factor_at = now() - interval '301 seconds' WHERE session_id = $1")
    .await;
    assert_eq!(site.grant(&owner, 1, "mod").await, "403 step_up_required");

    age(
        "UPDATE staff_sessions SET last_used_at = now() - interval '14 minutes'
         WHERE session_id = $1",
    )
    .await;
    assert_eq!(site.answer(read, &owner, None).await, "200 ok");
    let fresh = site
        .count(
            "SELECT COUNT(*) FROM staff_sessions WHERE last_used_at > now() - interval '1 minute'",
        )
        .await;
    assert_eq!(fresh, 1, "a request counts as use");
    age(
        "UPDATE staff_sessions SET last_used_at = now() - interval '15 minutes'
         WHERE session_id = $1",
    )
    .await;
    assert_eq!(
        site.answer(read, &owner, None).await,
        "403 admin_session_expired"
    );
    assert_eq!(
        site.answer("POST /api/admin/session", &owner, None).await,
        "200 ok",
        "a proof within thirty minutes reopens only the admin site"
    );
    assert_eq!(site.grant(&owner, 1, "mod").await, "403 step_up_required");
    let another = site.sign_in(owner.id).await;
    site.db.open_staff_session(&another.session).await;
    age("UPDATE auth_sessions SET second_factor_at = now() - interval '1801 seconds' WHERE session_id = $1").await;
    assert_eq!(
        site.answer("POST /api/admin/session", &owner, None).await,
        "403 step_up_required"
    );
    age("UPDATE auth_sessions SET second_factor_at = now(), authenticated_at = now() - interval '1801 seconds' WHERE session_id = $1").await;
    assert_eq!(
        site.answer("POST /api/admin/session", &owner, None).await,
        "403 step_up_required"
    );
    site.db.open_staff_session(&owner.session).await;
    age("UPDATE staff_sessions SET opened_at = now() - interval '8 hours' WHERE session_id = $1")
        .await;
    assert_eq!(
        site.answer(read, &owner, None).await,
        "403 admin_session_expired"
    );

    // The limits are settings, and the page is told when its session ends (A11-012).
    site.db.open_staff_session(&owner.session).await;
    let (_, state) = site.call("GET /api/admin/session", &owner, None).await;
    assert_eq!(state["data"]["idleSeconds"], 15 * 60, "{state}");
    let ends = state["data"]["endsInSeconds"].as_i64().unwrap();
    assert!((8 * 3_600 - 60..=8 * 3_600).contains(&ends), "{ends}");
    let settings = |idle: i32, reason: &str| {
        Some(
            json!({"idleMinutes": idle, "absoluteMinutes": 60, "stepUpSeconds": 120,
                    "dailyGrantLimit": 5000, "allowedNetworks": [], "reason": reason}),
        )
    };
    let change = "PUT /api/admin/security/settings";
    assert_eq!(
        site.answer(change, &owner, settings(0, "test")).await,
        "400 session_limits"
    );
    assert_eq!(
        site.answer(change, &owner, settings(5, " ")).await,
        "400 reason_required"
    );
    assert_eq!(
        site.answer(change, &owner, settings(5, "test")).await,
        "200 ok"
    );
    age(
        "UPDATE staff_sessions SET last_used_at = now() - interval '5 minutes'
         WHERE session_id = $1",
    )
    .await;
    assert_eq!(
        site.answer(read, &owner, None).await,
        "403 admin_session_expired"
    );

    site.db.open_staff_session(&owner.session).await;
    assert_eq!(
        site.answer("DELETE /api/admin/session", &owner, None).await,
        "200 ok"
    );
    assert_eq!(
        site.answer(read, &owner, None).await,
        "403 admin_session_required"
    );
    assert_eq!(
        site.answer("POST /api/admin/session", &owner, None).await,
        "403 step_up_required",
        "an explicit lock invalidates proof reuse"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn adm_010_the_address_list_cannot_lock_out_its_author_and_the_host_can_empty_it() {
    let site = Site::open().await;
    let owner = site.staff("Owner", "superadmin").await;
    let change = "PUT /api/admin/security/settings";
    let settings = |networks: &[&str]| {
        Some(
            json!({"idleMinutes": 15, "absoluteMinutes": 480, "stepUpSeconds": 300,
                    "dailyGrantLimit": 10000, "allowedNetworks": networks, "reason": "test"}),
        )
    };
    let read = |peer: &'static str, forwarded: Option<&'static str>| {
        let (site, token) = (&site, &owner.token);
        async move {
            let (status, _) = site
                .send("GET /api/admin/roles", Some(token), None, peer, forwarded)
                .await;
            status.as_u16()
        }
    };
    assert_eq!(
        site.answer(change, &owner, settings(&["198.51.100.0/24"]))
            .await,
        "409 would_lock_you_out"
    );
    assert_eq!(
        site.answer(change, &owner, settings(&["office"])).await,
        "400 allowed_networks"
    );
    assert_eq!(read("203.0.113.9", None).await, 200, "nothing changed");
    assert_eq!(
        site.answer(change, &owner, settings(&["192.0.2.0/24", "2001:db8::/32"]))
            .await,
        "200 ok"
    );
    assert_eq!(read("192.0.2.200", None).await, 200);
    assert_eq!(read("2001:db8::7", None).await, 200);
    assert_eq!(read("::ffff:192.0.2.7", None).await, 200);
    assert_eq!(read("203.0.113.9", None).await, 403);
    // Only the configured proxy may speak for somebody else.
    assert_eq!(read("203.0.113.9", Some("192.0.2.10")).await, 403);
    assert_eq!(read("10.0.0.1", Some("192.0.2.10")).await, 200);
    assert_eq!(read("10.0.0.1", Some("192.0.2.10, 203.0.113.9")).await, 403);
    let refused = site
        .count(
            "SELECT COUNT(*) FROM staff_audit_log
             WHERE refusal = 'address_not_allowed' AND client_address = '203.0.113.9'",
        )
        .await;
    assert_eq!(refused, 3);

    site.sql
        .batch_execute("UPDATE staff_security_settings SET allowed_networks = '{198.51.100.0/24}'")
        .await
        .unwrap();
    assert_eq!(read("192.0.2.10", None).await, 403);
    site.database.host_clear_allowed_networks().await.unwrap();
    assert_eq!(read("192.0.2.10", None).await, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn adm_014_to_016_the_audit_log_is_complete_atomic_and_append_only() {
    let site = Site::open().await;
    let owner = site.staff("Owner", "superadmin").await;
    let target = site.account("Target").await;
    assert_eq!(site.grant(&owner, target, "mod").await, "200 ok");
    let (_, found) = site
        .call(
            &format!("GET /api/admin/audit?action=staff.role_granted&targetId={target}"),
            &owner,
            None,
        )
        .await;
    let entry = &found["data"]["entries"][0];
    for (field, expected) in [
        ("actorUserId", json!(owner.id)),
        ("actorName", json!("Owner")),
        ("actorRoles", json!(["superadmin"])),
        ("source", json!("admin")),
        ("targetType", json!("staff")),
        ("reason", json!("test")),
        ("before", Value::Null),
        ("result", json!("done")),
        ("clientAddress", json!("192.0.2.10")),
    ] {
        assert_eq!(entry[field], expected, "{field}");
    }
    assert_eq!(entry["after"]["role"], "mod");
    assert_eq!(site.revoke(&owner, target).await, "200 ok");
    let last = "SELECT before_state ->> 'role' FROM staff_audit_log
                WHERE action = 'staff.role_revoked' ORDER BY id DESC LIMIT 1";
    let before: String = site.sql.query_one(last, &[]).await.unwrap().get(0);
    assert_eq!(before, "mod");

    // Refusals are on record: by the guard and by the action.
    assert_eq!(site.grant(&owner, owner.id, "mod").await, "403 own_account");
    let auditor = site.staff("Auditor", "auditor").await;
    assert_eq!(
        site.grant(&auditor, target, "mod").await,
        "403 permission_denied"
    );
    for (refusal, action) in [
        ("own_account", "staff.role_granted"),
        ("permission_denied", "route.refused"),
    ] {
        let query = format!(
            "SELECT COUNT(*) FROM staff_audit_log
             WHERE result = 'refused' AND refusal = '{refusal}' AND action = '{action}'"
        );
        assert_eq!(site.count(&query).await, 1, "{refusal}");
    }
    // Private data: opening it is on record.
    site.call("GET /api/admin/privacy/requests?userId=5", &owner, None)
        .await;
    let reads = "SELECT COUNT(*) FROM staff_audit_log WHERE action = 'route.private_read'
                 AND target_id = 'GET /api/admin/privacy/requests'";
    assert_eq!(site.count(reads).await, 1);

    // No interface changes it.
    for change in [
        "UPDATE staff_audit_log SET reason = 'nothing happened'",
        "DELETE FROM staff_audit_log",
        "TRUNCATE staff_audit_log",
    ] {
        let error = site.sql.batch_execute(change).await.unwrap_err();
        assert_eq!(error.code().unwrap().code(), "42501", "{change}");
    }
    // The retention job can remove what is old enough.
    site.sql
        .batch_execute(
            "INSERT INTO staff_audit_log (occurred_at, source, action, result)
             VALUES (now() - interval '6 months 1 day', 'host', 'test.old', 'done'),
                    (now() - interval '5 months', 'host', 'test.young', 'done')",
        )
        .await
        .unwrap();
    site.sql
        .batch_execute("DELETE FROM staff_audit_log WHERE action = 'test.old'")
        .await
        .unwrap();
    assert!(site
        .sql
        .batch_execute("DELETE FROM staff_audit_log WHERE action = 'test.young'")
        .await
        .is_err());

    // A change past the service leaves a trace too.
    let direct = "SELECT COUNT(*) FROM staff_audit_log
                  WHERE source = 'database' AND target_type = 'staff_role_grants'";
    let traces = site.count(direct).await;
    site.db.grant_staff_role(target, "support").await;
    assert_eq!(site.count(direct).await, traces + 1);
    site.sql
        .execute(
            "DELETE FROM staff_role_grants WHERE user_id = $1",
            &[&target],
        )
        .await
        .unwrap();

    // No entry, no change.
    site.sql
        .batch_execute(
            "ALTER TABLE staff_audit_log ADD CONSTRAINT broken
             CHECK (action <> 'staff.role_granted') NOT VALID",
        )
        .await
        .unwrap();
    assert_eq!(
        site.grant(&owner, target, "mod").await,
        "503 database_unavailable"
    );
    let held = format!("SELECT COUNT(*) FROM staff_role_grants WHERE user_id = {target}");
    assert_eq!(site.count(&held).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn privacy_decisions_need_the_permission_and_are_audited() {
    let site = Site::open().await;
    site.staff("Owner", "superadmin").await;
    let officer = site.staff("Officer", "privacy_officer").await;
    let subject = site.account("Subject").await;
    let request = |user_id: i32, request_type, key: &str| PrivacyRequestCreateInput {
        universe_id: 1,
        user_id,
        request_type,
        idempotency_key: key.to_string(),
        request_source: "rbac_postgres".to_string(),
        requester_ip_digest: None,
        encrypted_payload: None,
        erasure_cooling_off_seconds: Some(0),
    };
    let erasure = site
        .database
        .create_privacy_request(request(
            subject,
            PrivacyRequestType::Erasure,
            "subject-erasure",
        ))
        .await
        .unwrap();
    let decide = format!("POST /api/admin/privacy/requests/{}/decisions", erasure.id);
    let body = json!({"decision": "apply_legal_hold", "reasonCode": "court_order",
                      "expectedVersion": erasure.version});
    let moderator = site.staff("Moderator", "super_mod").await;
    assert_eq!(
        site.answer(&decide, &moderator, Some(body.clone())).await,
        "403 permission_denied"
    );
    // The database does not take the service's word for it either.
    let forged = site
        .database
        .record_privacy_admin_decision(PrivacyAdminDecisionInput {
            universe_id: 1,
            request_id: erasure.id,
            admin_user_id: moderator.id,
            decision: PrivacyAdminDecision::ApplyLegalHold,
            reason_code: "court_order".to_string(),
        })
        .await;
    assert!(forged.is_err());
    assert_eq!(site.answer(&decide, &officer, Some(body)).await, "200 ok");
    let row = site
        .sql
        .query_one(
            "SELECT actor_user_id, actor_roles, reason, after_state ->> 'decision'
             FROM staff_audit_log WHERE action = 'privacy.decision'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, i32>(0), officer.id);
    assert_eq!(row.get::<_, Vec<String>>(1), ["privacy_officer"]);
    assert_eq!(row.get::<_, String>(2), "court_order");
    assert_eq!(row.get::<_, String>(3), "apply_legal_hold");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restricted_staff_account_loses_its_roles_unless_it_is_the_last_superadmin() {
    let site = Site::open().await;
    let owner = site.staff("Owner", "superadmin").await;
    let second = site.staff("Second", "superadmin").await;
    let request = |user_id: i32| {
        site.database
            .create_privacy_request(PrivacyRequestCreateInput {
                universe_id: 1,
                user_id,
                request_type: PrivacyRequestType::Restriction,
                idempotency_key: format!("restrict-staff-{user_id}"),
                request_source: "rbac_postgres".to_string(),
                requester_ip_digest: None,
                encrypted_payload: None,
                erasure_cooling_off_seconds: None,
            })
    };
    // Both ask while there are two; by the time of the owner's, one is left.
    let mut jobs = std::collections::HashMap::new();
    for user_id in [owner.id, second.id] {
        request(user_id).await.unwrap();
        let claimed = site
            .database
            .claim_privacy_jobs("rbac-worker", Some(1), 1, 30)
            .await
            .unwrap();
        jobs.insert(user_id, claimed[0].id);
    }
    let restrict = |user_id: i32| {
        site.database
            .complete_privacy_restriction_job(jobs[&user_id], "rbac-worker")
    };
    assert!(restrict(second.id).await.unwrap());
    let grants = format!(
        "SELECT COUNT(*) FROM staff_role_grants WHERE user_id = {}",
        second.id
    );
    assert_eq!(site.count(&grants).await, 0);
    assert_eq!(
        site.count("SELECT COUNT(*) FROM users WHERE is_admin")
            .await,
        1
    );
    // Lifting the restriction does not bring the roles back.
    site.sql
        .execute(
            "UPDATE users SET privacy_restriction_active = FALSE,
                    privacy_restricted_at = NULL WHERE id = $1",
            &[&second.id],
        )
        .await
        .unwrap();
    assert_eq!(site.count(&grants).await, 0);

    let refused = restrict(owner.id).await.unwrap_err();
    assert!(refused.to_string().contains("last superadmin"), "{refused}");
    // Who is the last one already cannot ask, for this or for erasure.
    for request_type in [PrivacyRequestType::Restriction, PrivacyRequestType::Erasure] {
        let refused = site
            .database
            .create_privacy_request(PrivacyRequestCreateInput {
                universe_id: 1,
                user_id: owner.id,
                request_type,
                idempotency_key: format!("last-superadmin-{request_type:?}"),
                request_source: "rbac_postgres".to_string(),
                requester_ip_digest: None,
                encrypted_payload: None,
                erasure_cooling_off_seconds: None,
            })
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("last superadmin"), "{refused}");
    }
    assert_eq!(
        site.answer("GET /api/admin/roles", &owner, None).await,
        "200 ok"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn existing_administrators_become_role_holders_and_still_need_a_second_factor() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(136).await;
    let sql = db.client().await;
    sql.batch_execute(
        "INSERT INTO users (username, email, password_hash, universe_id, is_admin, is_banned)
         VALUES ('OldOwner', 'o@example.test', '!test!', 1, TRUE, FALSE),
                ('OldModerator', 'm@example.test', '!test!', 1, TRUE, FALSE),
                ('OldGameAdmin', 'g@example.test', '!test!', 1, TRUE, FALSE),
                ('OldBanned', 'b@example.test', '!test!', 1, TRUE, TRUE),
                ('OnlyListed', 'l@example.test', '!test!', 1, FALSE, FALSE),
                ('OldPlayer', 'p@example.test', '!test!', 1, FALSE, FALSE);
         INSERT INTO admin_users (user_id, admin_level)
         SELECT id, CASE username WHEN 'OldModerator' THEN 'moderator'
                                  WHEN 'OldGameAdmin' THEN 'game_admin'
                                  ELSE 'super_admin' END
         FROM users WHERE username IN ('OldModerator', 'OldGameAdmin', 'OnlyListed')",
    )
    .await
    .unwrap();
    drop(sql);
    db.migrate().await;
    let site = Site::on(db).await;
    let holders: Vec<(String, String, bool)> = site
        .sql
        .query(
            "SELECT users.username, COALESCE(roles.name, '-'), users.is_admin
             FROM users LEFT JOIN staff_role_grants ON user_id = users.id
             LEFT JOIN roles ON roles.id = role_id ORDER BY users.id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    let expected = [
        ("OldOwner", "superadmin", true),
        ("OldModerator", "mod", false),
        ("OldGameAdmin", "game_master", false),
        ("OldBanned", "-", false),
        ("OnlyListed", "-", false),
        ("OldPlayer", "-", false),
    ];
    assert_eq!(
        holders,
        expected.map(|(name, role, flag)| (name.to_string(), role.to_string(), flag))
    );
    let id: i32 = site
        .sql
        .query_one("SELECT id FROM users WHERE username = 'OldOwner'", &[])
        .await
        .unwrap()
        .get(0);
    let owner = site.sign_in(id).await;
    assert_eq!(
        site.answer("GET /api/admin/roles", &owner, None).await,
        "403 second_factor_enrolment_required"
    );
    assert!(site
        .database
        .host_issue_activation_code("OldOwner")
        .await
        .is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_command_makes_the_first_superadmin() {
    let site = Site::open().await;
    site.account("FirstOwner").await;
    let staff = |arguments: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_app-admin-api"))
            .arg("staff")
            .args(arguments)
            .env("DATABASE_URL", site.db.connection_url())
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };
    let (worked, printed) = staff(&["superadmin", "FirstOwner"]);
    assert!(worked && printed.contains("Activation code"), "{printed}");
    let (worked, listed) = staff(&["list"]);
    assert!(worked);
    assert_eq!(
        listed.trim(),
        "FirstOwner (account 1): superadmin, no approved second factor"
    );
    assert!(staff(&["allow-all-addresses"]).0);
    for wrong in [&["superadmin", "Nobody"][..], &["superadmin"], &["help"]] {
        assert!(!staff(wrong).0, "{wrong:?}");
    }
    let recorded = site
        .count("SELECT COUNT(*) FROM staff_audit_log WHERE source = 'host'")
        .await;
    assert_eq!(recorded, 2);
}

/// What the command `universus` asks: one line of JSON, the rules of the admin site,
/// and an entry in the audit log for every change.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_universus_gets_json_and_leaves_a_trace() {
    let site = Site::open().await;
    for name in ["FirstOwner", "Helper"] {
        site.account(name).await;
    }
    site.sql
        .execute(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Quiet', '', '!test!', 1)",
            &[],
        )
        .await
        .unwrap();
    let ask = |arguments: &str| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_app-admin-api"))
            .args(arguments.split(' '))
            .arg("--json")
            .env("DATABASE_URL", site.db.connection_url())
            .env("ADMIN_SITE_URL", "http://localhost:4305")
            .env(
                "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
                "dW5pdmVyc3VzLWxvY2FsLWV2aWRlbmNlLWtleS12MDE=",
            )
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let answer: Value = serde_json::from_str(text.trim())
            .unwrap_or_else(|_| panic!("{arguments}: {text}{:?}", output.stderr));
        assert_eq!(
            output.status.success(),
            answer["error"].is_null(),
            "{arguments}"
        );
        answer
    };
    let traces = "SELECT COUNT(*) FROM staff_audit_log WHERE source = 'host'";

    let made = ask("staff superadmin FirstOwner");
    assert!(made["code"].as_str().is_some_and(|code| code.len() >= 8));
    assert_eq!(made["validSeconds"], 3600);
    ask("staff grant Helper mod 1");
    let listed = ask("staff list");
    let helper = listed["staff"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["username"] == "Helper")
        .unwrap();
    assert_eq!(
        (&helper["role"], &helper["universe"]),
        (&json!("mod"), &json!(1))
    );
    assert_eq!(ask("staff revoke Helper mod")["taken"], 1);
    assert_eq!(ask("staff revoke Helper mod")["error"], "role_not_held");
    assert_eq!(ask("staff grant Helper emperor")["error"], "unknown_role");
    assert_eq!(ask("staff grant Nobody mod")["error"], "not_found");
    assert_eq!(
        ask("staff revoke FirstOwner superadmin")["error"],
        "last_superadmin"
    );
    let address = ask("staff address");
    let path = address["path"].as_str().unwrap();
    assert_eq!(address["ownPort"], format!("http://localhost:4305{path}"));
    assert_ne!(ask("staff rotate-address")["path"], path);

    let before = site.count(traces).await;
    let player = ask("player show Helper");
    assert_eq!(player["emailVerified"], false);
    assert!(!player.to_string().contains("Helper@example.test"));
    assert_eq!(site.count(traces).await, before + 1, "looking is on record");
    assert_eq!(ask("player verify-email Helper")["changed"], true);
    assert_eq!(ask("player verify-email Helper")["changed"], false);
    assert_eq!(ask("player show Helper")["emailVerified"], true);
    assert_eq!(
        ask("player verify-email Quiet")["error"],
        "account_has_no_address"
    );

    let created = ask("universe create Andromeda 2 closed online");
    assert_eq!(
        (&created["state"], &created["registrationOpen"]),
        (&json!("online"), &json!(false))
    );
    assert!(ask("universe create Andromeda 2 closed online")["error"].is_string());
    assert!(ask("universe create Fast 1000000 open online")["error"].is_string());
    let universes = ask("universe list");
    let names: Vec<&Value> = universes["universes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["name"])
        .collect();
    assert_eq!(names.iter().filter(|name| **name == "Andromeda").count(), 1);
    assert!(!names.contains(&&json!("Fast")));
    let recorded = site
        .count(
            "SELECT COUNT(*) FROM staff_audit_log
             WHERE source = 'host' AND action = 'universe.create'",
        )
        .await;
    assert!(recorded >= 1);
}
