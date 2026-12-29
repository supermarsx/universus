//! Direct superadmin gifts, household exclusions, review limits
//! and protection against benefiting from one's own prices (ACT-020 to
//! ACT-023). The lists below name every route that changes something, so a new one
//! fails here until somebody has said what it is worth.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use adapter_provider_payments::{Mode, Money, PaymentRecord, Provider};
use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::Request;
use axum::Router;
use platform_db::{
    AccountCreateInput, AuthSessionCreateInput, CosmeticPurchaseInput, Database, FleetLaunchInput,
    FleetSourceKind, PremiumPurchaseInput, PremiumShopError,
};
use platform_policy::Server;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;
use tower::ServiceExt;

/// A player gets something. Each is tried on the own account and the household.
const TO_A_PLAYER: &[&str] = &[
    "POST /api/admin/fleets/:id/recall",
    "POST /api/admin/fleets/:id/retry",
    "POST /api/admin/fleets/:id/send-home",
    "POST /api/admin/orders/:kind/:id/refund",
    "POST /api/admin/payments/orders/:id/refund",
    "POST /api/admin/payments/orders/:id/review",
    "POST /api/admin/planets/:id/edit",
    "POST /api/admin/planets/:id/move",
    "POST /api/admin/shop/purchases/:id/refund",
    "POST /api/admin/users/:id/achievements/:entry",
    "POST /api/admin/users/:id/badges/:entry",
    "POST /api/admin/users/:id/buildings",
    "POST /api/admin/users/:id/buildings/cancel",
    "POST /api/admin/users/:id/buildings/queue",
    "POST /api/admin/users/:id/dark-matter",
    "POST /api/admin/users/:id/leaderboard",
    "POST /api/admin/users/:id/research",
    "POST /api/admin/users/:id/resources",
    "POST /api/admin/users/:id/rewards/:entry",
    "POST /api/admin/users/:id/shop-grant",
    "POST /api/admin/users/:id/units",
];

/// Each exception has a successful delivery test below. A new endpoint
/// must still reject the actor as a target until explicitly covered.
const DIRECT_GIFTS: &[&str] = &[
    "POST /api/admin/fleets/:id/recall",
    "POST /api/admin/fleets/:id/retry",
    "POST /api/admin/fleets/:id/send-home",
    "POST /api/admin/planets/:id/edit",
    "POST /api/admin/planets/:id/move",
    "POST /api/admin/users/:id/buildings/cancel",
    "POST /api/admin/users/:id/buildings/queue",
    "POST /api/admin/users/:id/achievements/:entry",
    "POST /api/admin/users/:id/badges/:entry",
    "POST /api/admin/users/:id/buildings",
    "POST /api/admin/users/:id/dark-matter",
    "POST /api/admin/users/:id/leaderboard",
    "POST /api/admin/users/:id/research",
    "POST /api/admin/users/:id/resources",
    "POST /api/admin/users/:id/rewards/:entry",
    "POST /api/admin/users/:id/shop-grant",
    "POST /api/admin/users/:id/units",
];

/// Of those above: the fleet only goes on with its own flight. No approval and no
/// fresh sign-in, but not for the own fleet either.
const PUTS_A_FLEET_BACK: &[&str] = &[
    "POST /api/admin/fleets/:id/recall",
    "POST /api/admin/fleets/:id/retry",
];

/// A price or reward for whoever comes. Whoever set it gets nothing from it.
const PRICES: &[&str] = &[
    "PATCH /api/admin/achievements",
    "PATCH /api/admin/achievements/:id",
    "PATCH /api/admin/shop/items/:code",
    "POST /api/admin/payments/sales",
    "POST /api/admin/promotions/sales",
    "POST /api/admin/events",
    "POST /api/admin/events/:id/enabled",
    "POST /api/admin/seasons/:universe_id",
    "PUT /api/admin/payments/codes/:code",
    "PUT /api/admin/payments/packs/:code",
    "PUT /api/admin/payments/sales/:id",
    "PUT /api/admin/promotions/codes/:code",
    "PUT /api/admin/promotions/cosmetics/:code",
    "PUT /api/admin/promotions/matrix",
    "PUT /api/admin/promotions/sales/:id",
];

/// Carry out what somebody else asked for, with all rules of that change.
const SECOND_PERSON: &[&str] = &[
    "POST /api/admin/grants/:id/decision",
    "POST /api/admin/mcp/approvals/:id/approve",
];

/// The same for all players of a universe.
const FOR_EVERYBODY: &[&str] = &[
    "PATCH /api/admin/settings",
    "PATCH /api/admin/universes/:id",
    "POST /api/admin/maintenance/start",
    "POST /api/admin/maintenance/stop",
    "POST /api/admin/settings",
    "POST /api/admin/settings/history/:id/restore",
    "POST /api/admin/settings/reset",
    "POST /api/admin/universes",
    "POST /api/admin/universes/:id/registrations",
    "PUT /api/admin/payments/limits/:currency",
];

/// Gives nobody anything. Where a player is the target, the own account and
/// those above are refused all the same.
const NOTHING: &[&str] = &[
    "POST /api/admin/chat/channels",
    "POST /api/admin/chat/channels/:id/lines",
    "DELETE /api/admin/mcp/tokens/:id",
    "DELETE /api/admin/roles/:role_id",
    "DELETE /api/admin/session",
    "DELETE /api/admin/staff/:user_id/roles/:grant_id",
    "PATCH /api/admin/bots/:id",
    "PATCH /api/admin/status/incidents/:id",
    "POST /api/admin/ads/campaigns",
    "POST /api/admin/ads/images",
    "POST /api/admin/ads/images/:id/delete",
    "POST /api/admin/ads/networks",
    "POST /api/admin/anticheat/appeals/:id/decision",
    "POST /api/admin/anticheat/cases/:id/ban",
    "POST /api/admin/anticheat/cases/:id/opinion",
    "POST /api/admin/anticheat/findings/:id/judgement",
    "POST /api/admin/anticheat/rules/:key/reset",
    "POST /api/admin/bots",
    "POST /api/admin/bots/:id/pause",
    "POST /api/admin/bots/:id/remove",
    "POST /api/admin/bots/:id/resume",
    "POST /api/admin/bots/pause",
    "POST /api/admin/bots/remove",
    "POST /api/admin/bulk/block",
    "POST /api/admin/bulk/warn",
    "POST /api/admin/cases/:id/assign",
    "POST /api/admin/cases/:id/chat",
    "POST /api/admin/cases/:id/decision",
    "POST /api/admin/cases/:id/messages",
    "POST /api/admin/cases/:id/notes",
    "POST /api/admin/chat/lines/:id/delete",
    "POST /api/admin/universes/:id/chat/slow",
    "POST /api/admin/universes/:id/chat/clear",
    "POST /api/admin/deliveries/dead/:id/requeue",
    "POST /api/admin/mcp/approvals/:id/refuse",
    "POST /api/admin/mcp/policy",
    "POST /api/admin/mcp/policy/test",
    "POST /api/admin/mcp/policy/versions/:version/restore",
    "POST /api/admin/mcp/servers/:server",
    "POST /api/admin/mcp/tokens",
    "POST /api/admin/mcp/users/:id/tokens/revoke",
    "POST /api/admin/payments/differences/:id/resolve",
    "POST /api/admin/payments/orders/:id/check",
    "POST /api/admin/payments/reports",
    "POST /api/admin/privacy/bot-removals/approval",
    "POST /api/admin/privacy/holds",
    "POST /api/admin/privacy/holds/:id/release",
    "POST /api/admin/privacy/holds/:id/review",
    "POST /api/admin/privacy/requests/:request_id/decisions",
    "POST /api/admin/privacy/restrictions/:user_id/release",
    "POST /api/admin/privacy/retention/approval",
    "POST /api/admin/privacy/retention/run",
    "POST /api/admin/roles",
    "POST /api/admin/events/:id/cancel",
    "POST /api/admin/seasons/:universe_id/:id/cancel",
    "POST /api/admin/security/site-address/rotation",
    "POST /api/admin/session",
    "POST /api/admin/session/activation",
    "POST /api/admin/settings/old-secrets/erasure",
    "POST /api/admin/shards/:shard_id/drain",
    "POST /api/admin/shards/:shard_id/migrations/run",
    "POST /api/admin/shards/moves",
    "POST /api/admin/shards/moves/:move_id/cancel",
    "POST /api/admin/staff/:user_id/activation-code",
    "POST /api/admin/staff/:user_id/roles",
    "POST /api/admin/status/incidents",
    // Updating a support case records the reply and status only. Refunds use the payment route.
    "POST /api/admin/support/cases/:id",
    "POST /api/admin/users/:id/block",
    "POST /api/admin/users/:id/mute",
    "POST /api/admin/users/:id/unblock",
    "POST /api/admin/users/:id/unmute",
    "POST /api/admin/users/:id/verify-email",
    "POST /api/admin/users/:id/password-recovery",
    "POST /api/admin/users/:id/view",
    "POST /api/admin/users/:id/warn",
    "POST /api/admin/views/:id/end",
    "PUT /api/admin/ads/campaigns/:id",
    "PUT /api/admin/ads/networks/:id",
    "PUT /api/admin/ads/placements/:code",
    "PUT /api/admin/ads/settings",
    "PUT /api/admin/anticheat/rules/:key",
    "PUT /api/admin/communications/email",
    "PUT /api/admin/communications/kinds/:type_name",
    "PUT /api/admin/communications/sms",
    "PUT /api/admin/payments/settings",
    "PUT /api/admin/privacy/retention/categories/:category",
    "PUT /api/admin/privacy/retention/settings",
    "PUT /api/admin/promotions/attempts",
    "PUT /api/admin/roles/:role_id",
    "PUT /api/admin/security/settings",
    "PUT /api/admin/sign-in-providers/:provider/roles",
];

#[test]
fn every_route_that_changes_something_says_what_it_is_worth() {
    let mut classified = BTreeMap::new();
    for (kind, routes) in [
        ("to a player", TO_A_PLAYER),
        ("price", PRICES),
        ("second person", SECOND_PERSON),
        ("everybody", FOR_EVERYBODY),
        ("nothing", NOTHING),
    ] {
        for route in routes {
            assert_eq!(classified.insert(route.to_string(), kind), None, "{route}");
        }
    }
    let served: BTreeSet<String> = app_admin_api::route_policies()
        .iter()
        .filter(|route| route.method != "GET")
        .map(|route| format!("{} {}", route.method, route.path))
        .collect();
    let named: BTreeSet<String> = classified.keys().cloned().collect();
    assert_eq!(
        served.difference(&named).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "say in one of the lists what these are worth"
    );
    assert_eq!(
        named.difference(&served).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "these are gone"
    );

    // An assistant's tool is one of these routes and has no way around them.
    let mut giving = 0;
    for tool in platform_mcp::tools_of(Server::Staff).filter(|tool| tool.method != "GET") {
        let route = format!("{} {}", tool.method, tool.route);
        let kind = classified
            .get(&route)
            .unwrap_or_else(|| panic!("{} goes to {route}", tool.name));
        if *kind != "nothing" && !PUTS_A_FLEET_BACK.contains(&route.as_str()) {
            giving += 1;
            assert!(
                tool.approval,
                "{} gives something without a second person",
                tool.name
            );
        }
    }
    assert!(giving > 0);
}

#[test]
fn what_gives_something_needs_a_fresh_sign_in() {
    use app_admin_api::auth::AdminPolicy;
    for route in app_admin_api::route_policies() {
        let name = format!("{} {}", route.method, route.path);
        let is_harmless = PUTS_A_FLEET_BACK.contains(&name.as_str());
        // Checked again by the change, for what the assistant asked for.
        let is_approval = name.contains("/mcp/approvals/");
        if [TO_A_PLAYER, PRICES, SECOND_PERSON]
            .concat()
            .contains(&name.as_str())
            && !is_harmless
            && !is_approval
        {
            assert!(
                matches!(route.policy, AdminPolicy::Permission { step_up: true, .. }),
                "{name}"
            );
        }
    }
}

struct Office {
    db: TestDatabase,
    database: Database,
    sql: Client,
    app: Router,
}

struct Account {
    id: i32,
    planet: i32,
    token: String,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn key() -> String {
    platform_auth::generate_secure_id()[..20].to_string()
}

impl Office {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let database = db.database();
        Self {
            sql: db.client().await,
            app: app_admin_api::build_router(AppState::new(database.clone())),
            db,
            database,
        }
    }

    async fn account(&self, name: &str, email: &str, role: Option<&str>) -> Account {
        let account = self
            .database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: email.to_string(),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
        let id = account.id.parse().unwrap();
        platform_testkit::verify_address(&self.sql, id).await;
        if let Some(role) = role {
            self.db.grant_staff_role(id, role).await;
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
        let token = platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            "player",
            Some(issue.principal.universe_id),
            &session,
            issue.principal.auth_epoch,
        )
        .unwrap();
        let planet = self
            .sql
            .query_one("SELECT min(id) FROM planets WHERE user_id = $1", &[&id])
            .await
            .unwrap()
            .get(0);
        Account { id, planet, token }
    }

    async fn staff(&self, name: &str, role: &str) -> Account {
        let email = format!("{}@example.test", name.to_lowercase());
        self.account(name, &email, Some(role)).await
    }

    async fn player(&self, name: &str) -> Account {
        let email = format!("{}@example.test", name.to_lowercase());
        self.account(name, &email, None).await
    }

    async fn change(&self, route: &str, staff: &Account, mut body: Value) -> (u16, Value) {
        body["commandId"] = key().into();
        body["reason"] = "Ticket 7".into();
        let (method, uri) = route.split_once(' ').unwrap();
        let answer = self
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("authorization", format!("Bearer {}", staff.token))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = answer.status().as_u16();
        let bytes = hyper::body::to_bytes(answer.into_body()).await.unwrap();
        let answer: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let part = if status == 200 { "data" } else { "error" };
        (status, answer[part].clone())
    }

    async fn done(&self, route: &str, staff: &Account, body: Value) -> Value {
        let (status, answer) = self.change(route, staff, body).await;
        assert_eq!(status, 200, "{route}: {answer}");
        answer
    }

    async fn run(&self, sql: &str) {
        self.sql.batch_execute(sql).await.expect(sql);
    }

    async fn number(&self, sql: &str) -> i64 {
        self.sql.query_one(sql, &[]).await.expect(sql).get(0)
    }

    async fn dark_matter(&self, player: &Account) -> i64 {
        self.number(&format!(
            "SELECT dark_matter::BIGINT FROM users WHERE id = {}",
            player.id
        ))
        .await
    }

    /// Everything a player has that staff could change, as text.
    async fn belongings(&self, player: &Account) -> String {
        self.sql
            .query_one(
                "SELECT jsonb_build_object(
                    'dark_matter', (SELECT dark_matter FROM users WHERE id = $1),
                    'planets', (SELECT jsonb_agg(to_jsonb(planets) - 'last_update'
                                                 ORDER BY id) FROM planets WHERE user_id = $1),
                    'fleets', (SELECT jsonb_agg(status ORDER BY id) FROM fleets WHERE user_id = $1),
                    'orders', (SELECT jsonb_agg(review ORDER BY id) FROM payment_orders
                               WHERE user_id = $1),
                    'refunds', (SELECT COUNT(*) FROM payment_refunds),
                    'badges', (SELECT COUNT(*) FROM user_badges WHERE user_id = $1),
                    'achievements', (SELECT COUNT(*) FROM user_achievements
                                     WHERE user_id = $1 AND unlocked_at IS NOT NULL),
                    'rewards', (SELECT COUNT(*) FROM user_rewards WHERE user_id = $1),
                    'cosmetics', (SELECT COUNT(*) FROM player_cosmetics WHERE user_id = $1)
                 )::TEXT",
                &[&player.id],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// Something of this player for every route of [`TO_A_PLAYER`].
    async fn chances(&self, player: &Account, target: &Account) -> Vec<(String, Value)> {
        let id = player.id;
        let reference = format!("u{id}-0f8fad5bd9cb469fa16570867728950e");
        let record = serde_json::to_string(&PaymentRecord::new(
            Provider::Stripe,
            Mode::Test,
            reference.parse().unwrap(),
            Money::new(299, "USD".parse().unwrap()).unwrap(),
        ))
        .unwrap();
        self.run(&format!(
            "INSERT INTO research (user_id) VALUES ({id}) ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 10 WHERE user_id = {id};
             UPDATE planets SET small_cargo = 50, deuterium = 1000000 WHERE id = {};
             INSERT INTO construction_queue
                 (planet_id, location_type, building_type, level, start_time, end_time, metal_cost,
                  crystal_cost, deuterium_cost, status, paid, refund_state, failure_reason,
                  completed_at)
             VALUES ({}, 'planet', 'metal_mine', 9, now(), now(), 3000, 200, 0, 'failed', TRUE,
                     'owed', 'test', now());
             INSERT INTO payment_orders (reference, universe_id, shard_id, user_id, command_id,
                    pack_code, dark_matter, amount_minor, currency, provider, mode, record, country,
                    review)
             VALUES ('{reference}', 1, 'local', {id}, 'order-{id}-x', 'dm-500', 500, 299, 'USD',
                     'stripe', 'test', '{record}', 'PT', 'waiting');
             INSERT INTO premium_purchases (user_id, command_id, item_code, item, price)
             VALUES ({id}, 'bought-{id}', 'booster-research', '{{}}', 5);",
            player.planet, player.planet
        ))
        .await;
        let place = self
            .sql
            .query_one(
                "SELECT galaxy, system, position FROM planets WHERE id = $1",
                &[&target.planet],
            )
            .await
            .unwrap();
        let fleet = self
            .database
            .launch_fleet(FleetLaunchInput {
                user_id: id.to_string(),
                universe_id: 1,
                command_id: key(),
                mission_type: "transport".to_string(),
                source_kind: FleetSourceKind::Planet,
                origin_planet_id: player.planet.to_string(),
                origin_moon_id: None,
                target_kind: "planet".to_string(),
                target_galaxy: place.get(0),
                target_system: place.get(1),
                target_position: place.get(2),
                acs_group_id: None,
                ships: BTreeMap::from([("small_cargo".to_string(), 5)]),
                cargo_metal: 100,
                cargo_crystal: 0,
                cargo_deuterium: 0,
                speed_percent: 100,
                hold_seconds: 0,
            })
            .await
            .unwrap()
            .mission
            .id;
        let of = |table: &'static str| async move {
            self.number(&format!(
                "SELECT max(id)::BIGINT FROM {table} WHERE {}",
                match table {
                    "construction_queue" => format!("planet_id = {}", player.planet),
                    _ => format!("user_id = {id}"),
                }
            ))
            .await
        };
        let (failed, paid, bought) = (
            of("construction_queue").await,
            of("payment_orders").await,
            of("premium_purchases").await,
        );
        let planet = player.planet;
        let expected: Value = self.sql.query_one(
            "SELECT jsonb_build_object('name',name,'diameter',diameter,'fieldsBase',fields_base,
             'temperatureMin',temperature_min,'temperature',temperature,'planetType',planet_type)
             FROM planets WHERE id = $1", &[&planet]
        ).await.unwrap().get(0);
        let mut metadata = expected.clone();
        metadata["name"] = json!("Nova Vale");
        TO_A_PLAYER
            .iter()
            .map(|route| {
                let body = match route.rsplit('/').next().unwrap() {
                    "resources" => json!({"planetId": planet, "metal": 500}),
                    "units" => json!({"planetId": planet, "units": {"light_fighter": 5}}),
                    "cancel" => json!({"planetId":planet,"orderId":failed}),
                    "leaderboard" => json!({"hidden":true}),
                    "research" => json!({"technology":"energy_tech","expectedLevel":0,"level":1}),
                    "buildings" | "queue" => {
                        json!({"planetId": planet, "building": "metal_mine", "level": 5})
                    }
                    "shop-grant" => {
                        json!({"code":"officer-commander","cosmetic":false,"expectedPrice":5000})
                    }
                    "dark-matter" => json!({"amount": 5}),
                    "edit" => json!({"userId":id,"expected":expected,"metadata":metadata}),
                    "move" => json!({"galaxy": 7, "system": 300, "position": 9}),
                    "review" => json!({"approve": true}),
                    "refund" if route.contains("payments") => json!({"amountMinor": 1}),
                    _ => json!({}),
                };
                let number = match *route {
                    route if route.contains("/fleets/") => fleet.clone(),
                    route if route.contains("/orders/:kind") => failed.to_string(),
                    route if route.contains("/payments/") => paid.to_string(),
                    route if route.contains("/purchases/") => bought.to_string(),
                    route if route.contains("/planets/") => planet.to_string(),
                    _ => id.to_string(),
                };
                let route = route
                    .replace(":kind", "building")
                    .replace(":id", &number)
                    .replace(":entry", "1");
                (route, body)
            })
            .collect()
    }

    async fn buy_item(&self, player: &Account) -> Result<Value, PremiumShopError> {
        let price = self
            .number("SELECT price::BIGINT FROM premium_items WHERE code = 'booster-research'")
            .await as i32;
        self.database
            .buy_premium_item(
                player.id,
                &PremiumPurchaseInput {
                    command_id: key(),
                    item_code: "booster-research".to_string(),
                    price,
                    planet_id: None,
                    gift_to: None,
                },
            )
            .await
    }

    async fn buy_cosmetic(&self, player: &Account, price: i32) -> Result<Value, PremiumShopError> {
        self.database
            .buy_cosmetic(
                player.id,
                &CosmeticPurchaseInput {
                    command_id: key(),
                    code: "matrix-badge".to_string(),
                    price,
                    promo_code: None,
                },
            )
            .await
    }
}

/// ACT-020. Every route that gives something, on the own account and on that of
/// somebody of the same household, for the most powerful role there is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn superadmins_cannot_benefit_household_members_or_self_target_other_actions() {
    let office = Office::open().await;
    let boss = office.staff("Boss", "superadmin").await;
    // The three signs of a household: the mailbox, a declaration, a finding.
    let same_mailbox = office
        .account("Second", "boss+second@example.test", None)
        .await;
    let declared = office.player("Partner").await;
    let found = office.player("Flatmate").await;
    let stranger = office.player("Stranger").await;
    office
        .run(&format!(
            "INSERT INTO household_declarations (user_id, universe_id, declared_name)
             VALUES ({}, 1, 'boss');
             INSERT INTO antiabuse_findings (universe_id, user_id, other_id, rule_key, rule_version,
                    severity, action, is_trial, evidence, covers_until)
             VALUES (1, {}, {}, 'shared_access', 0, 2, 'flag', FALSE, '{{}}', now())",
            declared.id, found.id, boss.id
        ))
        .await;

    for (player, refusal) in [
        (&boss, "own_account"),
        (&same_mailbox, "own_household"),
        (&declared, "own_household"),
        (&found, "own_household"),
    ] {
        let chances = office.chances(player, &stranger).await;
        assert_eq!(chances.len(), TO_A_PLAYER.len());
        let before = office.belongings(player).await;
        for (pattern, (route, body)) in TO_A_PLAYER.iter().zip(chances) {
            if player.id == boss.id && DIRECT_GIFTS.contains(pattern) {
                continue;
            }
            assert_eq!(
                office.change(&route, &boss, body).await,
                (403, json!(refusal)),
                "{route}"
            );
        }
        assert_eq!(office.belongings(player).await, before);
    }
    // Each refusal is on record.
    let logged = office
        .number(
            "SELECT COUNT(*) FROM staff_audit_log
             WHERE result = 'refused' AND refusal IN ('own_account', 'own_household')",
        )
        .await;
    assert_eq!(logged, (4 * TO_A_PLAYER.len() - DIRECT_GIFTS.len()) as i64);

    // The same requests are fine for somebody else, so the refusals above were
    // not about their form.
    let chances = office.chances(&stranger, &found).await;
    for (route, body) in chances {
        let (status, answer) = office.change(&route, &boss, body).await;
        assert!(
            status == 200 || matches!(status, 409 | 404),
            "{route}: {status} {answer}"
        );
        assert!(
            !["own_account", "own_household"].contains(&answer.as_str().unwrap_or_default()),
            "{route}: {answer}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn superadmin_can_adjust_own_gameplay_in_both_directions_but_not_peers() {
    let office = Office::open().await;
    let boss = office.staff("Boss", "superadmin").await;
    let peer = office.staff("Peer", "superadmin").await;
    let master = office.staff("Master", "game_master").await;
    let finance = office.staff("Finance", "finance").await;
    let route = |who: &Account, action: &str| format!("POST /api/admin/users/{}/{action}", who.id);
    let planet = boss.planet;
    let stock = |column: &str| format!("SELECT {column}::BIGINT FROM planets WHERE id={planet}");
    let metal = office.number(&stock("metal")).await;
    let dm = office.dark_matter(&boss).await;
    for (action, body) in [
        ("resources", json!({"planetId":planet,"metal":500})),
        ("units", json!({"planetId":planet,"units":{"cruiser":3}})),
        (
            "research",
            json!({"technology":"energy_technology","expectedLevel":0,"level":3}),
        ),
        (
            "buildings",
            json!({"planetId":planet,"building":"robotics_factory","level":4}),
        ),
        ("leaderboard", json!({"hidden":true})),
        ("dark-matter", json!({"amount":100})),
    ] {
        office.done(&route(&boss, action), &boss, body).await;
    }
    assert!(office.number(&stock("metal")).await >= metal + 500);
    assert_eq!(office.number(&stock("cruiser")).await, 3);
    assert_eq!(office.number(&stock("robotics_factory")).await, 4);
    assert_eq!(
        office
            .number(&format!(
                "SELECT energy_technology::BIGINT FROM research WHERE user_id={}",
                boss.id
            ))
            .await,
        3
    );
    assert_eq!(office.dark_matter(&boss).await, dm + 100);
    for (action, body) in [
        ("resources", json!({"planetId":planet,"metal":-1})),
        (
            "resources",
            json!({"planetId":planet,"metal":3,"crystal":-1}),
        ),
        ("units", json!({"planetId":planet,"units":{"cruiser":-1}})),
        (
            "units",
            json!({"planetId":planet,"units":{"cruiser":-1,"light_fighter":3}}),
        ),
        ("leaderboard", json!({"hidden":false})),
        ("dark-matter", json!({"amount":-1})),
        (
            "research",
            json!({"technology":"energy_technology","expectedLevel":3,"level":2}),
        ),
        (
            "buildings",
            json!({"planetId":planet,"building":"robotics_factory","level":1}),
        ),
    ] {
        office.done(&route(&boss, action), &boss, body).await;
    }
    assert_eq!(office.number(&stock("cruiser")).await, 1);
    assert_eq!(office.number(&stock("robotics_factory")).await, 1);
    assert_eq!(office.dark_matter(&boss).await, dm + 99);
    assert_eq!(
        office
            .change(
                &route(&peer, "resources"),
                &boss,
                json!({"planetId":peer.planet,"metal":1})
            )
            .await,
        (403, json!("target_outranks"))
    );
    for (actor, action, body) in [
        (
            &master,
            "resources",
            json!({"planetId":master.planet,"metal":5}),
        ),
        (
            &master,
            "units",
            json!({"planetId":master.planet,"units":{"cruiser":1}}),
        ),
        (&finance, "dark-matter", json!({"amount":5})),
        (
            &finance,
            "shop-grant",
            json!({"code":"officer-commander","cosmetic":false,"expectedPrice":5000}),
        ),
        (&finance, "badges/1", json!({})),
    ] {
        assert_eq!(
            office.change(&route(actor, action), actor, body).await,
            (403, json!("own_account")),
            "{action}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn superadmin_self_rewards_and_shop_grants_still_require_applicable_review() {
    let office = Office::open().await;
    let boss = office.staff("Boss", "superadmin").await;
    let id = boss.id;
    let user = format!("/api/admin/users/{id}");
    let gifts = format!("GET {user}/gifts");
    let catalogue = office.done(&gifts, &boss, json!({})).await;
    let entry = |list: &Value, kind: &str, code: &str| {
        list[kind]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["code"] == code)
            .unwrap()
            .clone()
    };
    let start = office.dark_matter(&boss).await;
    let effect = format!(
        "SELECT count(*) FROM premium_effects WHERE user_id={id} AND item_code='officer-commander'"
    );
    let shop = office
        .done(
            &format!("POST {user}/shop-grant"),
            &boss,
            json!({"code":"officer-commander","cosmetic":false,"expectedPrice":5000}),
        )
        .await;
    assert_eq!(shop["waiting"], true);
    assert_eq!(office.number(&effect).await, 0);
    let decision = |grant: &Value| format!("POST /api/admin/grants/{}/decision", grant["grantId"]);
    let confirmed = office
        .done(&decision(&shop), &boss, json!({"approve":true}))
        .await;
    assert_eq!(confirmed["approved"], true);
    assert_eq!(
        office
            .number(&format!(
                "SELECT COUNT(*) FROM staff_audit_log WHERE action='grant.approve'
         AND actor_user_id={id} AND result='done' AND after_state->>'soleAdmin'='true'"
            ))
            .await,
        1
    );
    assert_eq!(office.number(&effect).await, 1);
    assert_eq!(office.dark_matter(&boss).await, start);
    let items = [
        ("achievements", "fleet_admiral"),
        ("badges", "cadet"),
        ("rewards", "battle_hardened"),
    ];
    for (kind, code) in items {
        let item = entry(&catalogue, kind, code);
        assert_eq!(item["given"], false);
        let path = format!("POST {user}/{kind}/{}", item["id"]);
        let result = office.done(&path, &boss, json!({})).await;
        assert_ne!(result["waiting"], true, "{path}");
    }
    let delivered = office.done(&gifts, &boss, json!({})).await;
    for (kind, code) in items {
        assert_eq!(
            entry(&delivered, kind, code)["given"],
            true,
            "{kind} {code}"
        );
    }
    let peer = office.staff("Peer", "superadmin").await;
    let prior = office.dark_matter(&boss).await;
    let waiting = office
        .done(
            &format!("POST {user}/dark-matter"),
            &boss,
            json!({"amount":11_000}),
        )
        .await;
    assert_eq!(waiting["waiting"], true);
    let approve = decision(&waiting);
    let housemate = office
        .account(
            "Housemate",
            "boss+housemate@example.test",
            Some("superadmin"),
        )
        .await;
    assert_eq!(
        office
            .change(&approve, &housemate, json!({"approve":true}))
            .await,
        (403, json!("own_household"))
    );
    assert_eq!(
        office
            .change(&approve, &boss, json!({"approve":true}))
            .await,
        (409, json!("grant_second_person"))
    );
    assert_eq!(office.dark_matter(&boss).await, prior);
    office.done(&approve, &peer, json!({"approve":true})).await;
    assert_eq!(office.dark_matter(&boss).await, prior + 11_000);
    assert_eq!(
        office
            .change(&approve, &peer, json!({"approve":true}))
            .await,
        (409, json!("grant_decided"))
    );
    assert_eq!(office.dark_matter(&boss).await, prior + 11_000);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sole_admin_can_explicitly_approve_a_grant_until_another_admin_is_added() {
    let office = Office::open().await;
    let boss = office.staff("Boss", "superadmin").await;
    let ada = office.player("Ada").await;
    let start = office.dark_matter(&ada).await;
    let give = format!("POST /api/admin/users/{}/dark-matter", ada.id);
    let list = || async {
        let response = office.done("GET /api/admin/grants", &boss, json!({})).await;
        response["grants"][0].clone()
    };
    let ask = || async {
        let waiting = office.done(&give, &boss, json!({"amount":11_000})).await;
        assert_eq!(waiting["waiting"], true);
        format!("POST /api/admin/grants/{}/decision", waiting["grantId"])
    };
    let decision = ask().await;
    assert_eq!(office.dark_matter(&ada).await, start);
    let row = list().await;
    assert_eq!(row["own"], true);
    assert_eq!(row["soleAdminMayApprove"], true);
    assert_eq!(
        office
            .change(&decision, &boss, json!({"approve":false}))
            .await,
        (409, json!("grant_second_person"))
    );
    office.done(&decision, &boss, json!({"approve":true})).await;
    assert_eq!(office.dark_matter(&ada).await, start + 11_000);
    let row = list().await;
    assert_eq!(row["state"], "approved");
    assert_eq!(row["decidedBy"]["id"], boss.id);
    assert_eq!(row["soleAdminMayApprove"], false);

    let decision = ask().await;
    assert_eq!(list().await["soleAdminMayApprove"], true);
    let second = office.staff("Second", "superadmin").await;
    assert_eq!(list().await["soleAdminMayApprove"], false);
    assert_eq!(
        office
            .change(&decision, &boss, json!({"approve":true}))
            .await,
        (409, json!("grant_second_person"))
    );
    assert_eq!(office.dark_matter(&ada).await, start + 11_000);
    office
        .done(&decision, &second, json!({"approve":true}))
        .await;
    assert_eq!(office.dark_matter(&ada).await, start + 22_000);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shop_grants_require_review_without_spending_or_creating_a_purchase() {
    let office = Office::open().await;
    let finance = office.staff("Finance", "finance").await;
    let boss = office.staff("Boss", "superadmin").await;
    let ada = office.player("Ada").await;
    let before = office.dark_matter(&ada).await;
    let path = format!("POST /api/admin/users/{}/shop-grant", ada.id);
    let gift = json!({"code":"officer-commander","cosmetic":false,"expectedPrice":5000});
    let effects = format!(
        "SELECT COUNT(*) FROM premium_effects WHERE user_id={} AND item_code='officer-commander'",
        ada.id
    );
    let answer = office.done(&path, &finance, gift.clone()).await;
    assert_eq!(answer["waiting"], true);
    assert_eq!(office.number(&effects).await, 0);
    let decide = format!("POST /api/admin/grants/{}/decision", answer["grantId"]);
    assert_eq!(
        office
            .change(&decide, &finance, json!({"approve":true}))
            .await
            .0,
        409
    );
    office.done(&decide, &boss, json!({"approve":true})).await;
    assert_eq!(office.number(&effects).await, 1);
    assert_eq!(office.change(&path, &finance, gift).await.0, 409);
    let beam = json!({"code":"fleet-pink","cosmetic":true,"expectedPrice":850});
    assert_eq!(office.change(&path, &finance, beam.clone()).await.0, 409);
    office
        .run(&format!(
            "INSERT INTO matrix_progress(user_id,source,points) VALUES ({},'earlier',120)",
            ada.id
        ))
        .await;
    office
        .run("UPDATE cosmetics SET stock_limit=1 WHERE code='comet-avatar'")
        .await;
    for gift in [
        beam,
        json!({"code":"comet-avatar","cosmetic":true,"expectedPrice":300}),
        json!({"code":"pack-starter","cosmetic":false,"expectedPrice":1000,"planetId":ada.planet}),
    ] {
        let request = office.done(&path, &finance, gift).await;
        let decision = format!("POST /api/admin/grants/{}/decision", request["grantId"]);
        office.done(&decision, &boss, json!({"approve":true})).await;
    }
    assert_eq!(office.number(&format!(
        "SELECT COUNT(*) FROM player_cosmetics WHERE user_id={} AND kind='fleet_beam' AND cosmetic_code='fleet-pink'",
        ada.id
    )).await,1);
    assert_eq!(
        office
            .number("SELECT stock_used FROM cosmetics WHERE code='comet-avatar'")
            .await,
        1
    );
    let stale = office
        .done(
            &path,
            &finance,
            json!({"code":"officer-admiral","cosmetic":false,"expectedPrice":5000}),
        )
        .await;
    office
        .run(
            "UPDATE premium_items SET duration_hours=duration_hours+1 WHERE code='officer-admiral'",
        )
        .await;
    let approval = format!("POST /api/admin/grants/{}/decision", stale["grantId"]);
    assert_eq!(
        office
            .change(&approval, &boss, json!({"approve":true}))
            .await
            .0,
        409
    );
    assert_eq!(
        office
            .number("SELECT count(*) FROM premium_effects WHERE item_code='officer-admiral'")
            .await,
        0
    );
    assert_eq!(office.dark_matter(&ada).await, before);
    assert_eq!(
        office
            .number(&format!(
                "SELECT COUNT(*) FROM premium_purchases WHERE user_id={}",
                ada.id
            ))
            .await,
        0
    );
}

/// ACT-022.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dark_matter_above_the_limit_waits_for_somebody_else() {
    let office = Office::open().await;
    let finance = office.staff("Finance", "finance").await;
    let boss = office.staff("Boss", "superadmin").await;
    let ada = office.player("Ada").await;
    let start = office.dark_matter(&ada).await;
    let give = format!("POST /api/admin/users/{}/dark-matter", ada.id);

    // The limit counts what one person gave in a day, not a single request.
    office.done(&give, &finance, json!({"amount": 6_000})).await;
    let answer = office.done(&give, &finance, json!({"amount": 6_000})).await;
    assert_eq!(answer["waiting"], true, "{answer}");
    assert_eq!(office.dark_matter(&ada).await, start + 6_000);
    let decide = format!("POST /api/admin/grants/{}/decision", answer["grantId"]);
    assert_eq!(
        office
            .change(&decide, &finance, json!({"approve": true}))
            .await,
        (409, json!("grant_second_person"))
    );
    // Taking away is not giving.
    office.done(&give, &finance, json!({"amount": -500})).await;

    // Nobody of the player's household approves, nor of the one who asked.
    let friend = office
        .account("Friend", "ada+friend@example.test", Some("finance"))
        .await;
    assert_eq!(
        office
            .change(&decide, &friend, json!({"approve": true}))
            .await,
        (403, json!("own_household"))
    );
    let partner = office
        .account("Partner", "finance+2@example.test", Some("finance"))
        .await;
    assert_eq!(
        office
            .change(&decide, &partner, json!({"approve": true}))
            .await,
        (409, json!("grant_second_person"))
    );
    office.done(&decide, &boss, json!({"approve": true})).await;
    assert_eq!(office.dark_matter(&ada).await, start + 11_500);
    assert_eq!(
        office
            .change(&decide, &boss, json!({"approve": true}))
            .await,
        (409, json!("grant_decided"))
    );
    // The ledger names the one who gave, the log both.
    let given_by = office
        .number(&format!(
            "SELECT staff_id::BIGINT FROM dark_matter_ledger WHERE user_id = {}
             ORDER BY id DESC LIMIT 1",
            ada.id
        ))
        .await;
    assert_eq!(given_by, i64::from(finance.id));
    for (action, actor) in [("grant.request", &finance), ("grant.approve", &boss)] {
        let entries = office
            .number(&format!(
                "SELECT COUNT(*) FROM staff_audit_log
                 WHERE action = '{action}' AND result = 'done' AND actor_user_id = {}
                   AND reason = 'Ticket 7'",
                actor.id
            ))
            .await;
        assert_eq!(entries, 1, "{action}");
    }

    // A refusal, and a requester who lost the right meanwhile.
    let second = office.done(&give, &finance, json!({"amount": 9_000})).await;
    let route = format!("POST /api/admin/grants/{}/decision", second["grantId"]);
    office.done(&route, &boss, json!({"approve": false})).await;
    let third = office.done(&give, &finance, json!({"amount": 9_000})).await;
    office
        .run(&format!(
            "DELETE FROM staff_role_grants WHERE user_id = {}",
            finance.id
        ))
        .await;
    let route = format!("POST /api/admin/grants/{}/decision", third["grantId"]);
    assert_eq!(
        office.change(&route, &boss, json!({"approve": true})).await,
        (409, json!("requester_lost_access"))
    );
    assert_eq!(office.dark_matter(&ada).await, start + 11_500);

    // Rewards of achievements, codes and seasons follow the same rule.
    let everybody = office
        .done(
            "PATCH /api/admin/achievements/2",
            &boss,
            json!({"reward": {"type": "darkMatter", "amount": 5_000}}),
        )
        .await;
    assert_eq!(everybody["waiting"], true, "without an end");
    let code = json!({"kind": "dark_matter", "amount": 500, "maxUses": 100, "startsAt": now() - 60,
                      "endsAt": now() + 86_400, "active": true});
    let many = office
        .done("PUT /api/admin/promotions/codes/MANY", &boss, code)
        .await;
    assert_eq!(many["waiting"], true, "50,000 together");
    let season = json!({"name": "Spring", "category": "economy", "startsAtUnix": now(),
                        "endsAtUnix": now() + 900,
                        "rewards": [{"toRank": 100, "darkMatter": 500}]});
    let season = office
        .done("POST /api/admin/seasons/1", &boss, season)
        .await;
    assert_eq!(season["waiting"], true, "50,000 together");
    assert_eq!(office.number("SELECT COUNT(*) FROM ladders").await, 0);

    // The page shows a request with what it would do.
    let request = Request::get("/api/admin/grants")
        .header("authorization", format!("Bearer {}", boss.token))
        .body(Body::empty())
        .unwrap();
    let answer = office.app.clone().oneshot(request).await.unwrap();
    let bytes = hyper::body::to_bytes(answer.into_body()).await.unwrap();
    let listed: Value = serde_json::from_slice(&bytes).unwrap();
    let waiting: Vec<_> = listed["data"]["grants"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|grant| grant["state"] == "waiting")
        .collect();
    assert_eq!(waiting.len(), 4, "{listed}");
    assert_eq!(waiting[0]["own"], true);
}

/// A ban, even one without an end, can be lifted: what is asked for such a
/// player can be approved, as it can be given at once. An erased one gets nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_banned_player_can_still_be_given_something_and_an_erased_one_not() {
    let office = Office::open().await;
    let finance = office.staff("Finance", "finance").await;
    let boss = office.staff("Boss", "superadmin").await;
    let mut asked = Vec::new();
    for name in ["Banned", "Gone"] {
        let player = office.player(name).await;
        let give = format!("POST /api/admin/users/{}/dark-matter", player.id);
        let answer = office
            .done(&give, &finance, json!({"amount": 15_000}))
            .await;
        assert_eq!(answer["waiting"], true, "{answer}");
        let decide = format!("POST /api/admin/grants/{}/decision", answer["grantId"]);
        asked.push((player, give, decide));
    }
    let (banned, give, decide) = &asked[0];
    office
        .run(&format!(
            "INSERT INTO account_suspensions (user_id, reason) VALUES ({}, 'Automation')",
            banned.id
        ))
        .await;
    let start = office.dark_matter(banned).await;
    office.done(give, &boss, json!({"amount": 400})).await;
    office.done(decide, &boss, json!({"approve": true})).await;
    assert_eq!(office.dark_matter(banned).await, start + 15_400);

    // The erasure itself, with all it sets, is tested with privacy.
    let (gone, _, decide) = &asked[1];
    office
        .run(&format!(
            "ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent;
             UPDATE users SET privacy_erased_at = now() WHERE id = {}",
            gone.id
        ))
        .await;
    assert_eq!(
        office.change(decide, &boss, json!({"approve": true})).await,
        (404, json!("not_found"))
    );
}

/// ACT-024. What the page of a player offers, and what comes of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn staff_choose_an_achievement_a_badge_or_a_reward_for_a_player() {
    let office = Office::open().await;
    let finance = office.staff("Finance", "finance").await;
    let boss = office.staff("Boss", "superadmin").await;
    let master = office.staff("Master", "game_master").await;
    let ada = office.player("Ada").await;
    let list = format!("GET /api/admin/users/{}/gifts", ada.id);
    let entry = |gifts: &Value, kind: &str, code: &str| {
        let found = gifts[kind].as_array().unwrap().iter();
        let found = found.clone().find(|entry| entry["code"] == code);
        found.unwrap_or_else(|| panic!("{kind} {code}")).clone()
    };

    // Whoever may give sees the choice, also without the right to the catalogue.
    for refused in [
        "GET /api/admin/achievements",
        "PATCH /api/admin/achievements/1",
    ] {
        let answer = office.change(refused, &finance, json!({"points": 1})).await;
        assert_eq!(answer, (403, json!("permission_denied")), "{refused}");
    }
    assert_eq!(
        office.change(&list, &master, json!({})).await,
        (403, json!("permission_denied"))
    );
    assert_eq!(
        office
            .change("GET /api/admin/users/2000000000/gifts", &finance, json!({}))
            .await,
        (404, json!("not_found"))
    );
    let gifts = office.done(&list, &finance, json!({})).await;
    let secret = entry(&gifts, "achievements", "secret_expedition");
    assert_eq!(secret["name"], "The Long Silence");
    // Its badge, too, which players do not see.
    assert_eq!(entry(&gifts, "badges", "voyager")["given"], false);
    let admiral = entry(&gifts, "achievements", "fleet_admiral");
    assert_eq!(admiral["badge"], "admiral");
    assert_eq!(admiral["given"], false);
    let worth = admiral["reward"]["amount"].as_i64().unwrap();
    let route = |kind: &str, entry: &Value| {
        format!(
            "POST /api/admin/users/{}/{kind}/{}",
            ada.id,
            entry["id"].as_i64().unwrap()
        )
    };

    // Above the limit it waits, and the second person sees what it is.
    office
        .run(&format!(
            "UPDATE staff_security_settings SET daily_grant_limit = {}",
            worth - 1
        ))
        .await;
    let start = office.dark_matter(&ada).await;
    let give = route("achievements", &admiral);
    let asked = office.done(&give, &finance, json!({})).await;
    assert_eq!(asked["waiting"], true, "{asked}");
    let waiting = office.done("GET /api/admin/grants", &boss, json!({})).await;
    assert_eq!(waiting["grants"][0]["entry"], "fleet_admiral", "{waiting}");
    let decide = format!("POST /api/admin/grants/{}/decision", asked["grantId"]);

    // Neither a banned player nor one on hold gets it, whoever says yes.
    let badge = route("badges", &entry(&gifts, "badges", "cadet"));
    let reward = route("rewards", &entry(&gifts, "rewards", "battle_hardened"));
    let block = format!("POST /api/admin/users/{}/block", ada.id);
    let unblock = format!("POST /api/admin/users/{}/unblock", ada.id);
    office
        .done(&block, &boss, json!({"endsAtUnix": null}))
        .await;
    // A ban brings the resources up to date, so this is read after it.
    let before = office.belongings(&ada).await;
    let yes = json!({"approve": true});
    // Who may not read about legal holds gets one answer for both, so that it
    // does not tell them which it is. `give` would wait for approval, so it is
    // refused while it is only tried out.
    let second = office.staff("Second", "finance").await;
    let refused = |cause: &'static str| {
        let (office, boss, finance, second) = (&office, &boss, &finance, &second);
        let (give, badge, reward, decide, yes) = (&give, &badge, &reward, &decide, &yes);
        async move {
            for (person, code) in [(boss, cause), (finance, "gift_not_possible")] {
                for route in [give, badge, reward] {
                    assert_eq!(
                        office.change(route, person, json!({})).await,
                        (409, json!(code)),
                        "{route}"
                    );
                }
            }
            for (person, code) in [(boss, cause), (second, "gift_not_possible")] {
                assert_eq!(
                    office.change(decide, person, yes.clone()).await,
                    (409, json!(code))
                );
            }
        }
    };
    refused("player_banned").await;
    assert_eq!(office.belongings(&ada).await, before);
    office.done(&unblock, &boss, json!({})).await;
    let before = office.belongings(&ada).await;
    office
        .run(&format!(
            "INSERT INTO privacy_legal_holds (universe_id, user_id, reason, review_on)
             VALUES (1, {}, 'A court asked for it', CURRENT_DATE + 30)",
            ada.id
        ))
        .await;
    refused("player_held").await;
    assert_eq!(office.belongings(&ada).await, before);
    // A correction is no present: it stays possible.
    let correct = format!("POST /api/admin/users/{}/dark-matter", ada.id);
    office.done(&correct, &finance, json!({"amount": 7})).await;
    let start = start + 7;

    // The log is read by people without that right, too. It says the same for
    // everybody, whoever was refused.
    let auditor = office.staff("Auditor", "auditor").await;
    let log = office
        .done(
            "GET /api/admin/audit?result=refused&limit=200",
            &auditor,
            json!({}),
        )
        .await;
    let refusals: Vec<_> = log["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["refusal"] != "permission_denied")
        .map(|entry| entry["refusal"].as_str().unwrap())
        .collect();
    assert_eq!(refusals, ["gift_not_possible"; 16]);
    let given = office
        .done("GET /api/admin/grants", &finance, json!({}))
        .await;
    for told in [&log, &given] {
        for word in ["player_held", "player_banned", "legal", "hold"] {
            assert!(!told.to_string().contains(word), "{word}: {told}");
        }
    }
    office
        .run(
            "UPDATE privacy_legal_holds SET released_at = now(),
                    release_reason = 'The court has decided'",
        )
        .await;

    // The request is still there, and now it is carried out.
    office.done(&decide, &boss, yes).await;
    assert_eq!(office.dark_matter(&ada).await, start + worth);
    office.done(&badge, &finance, json!({})).await;
    office.done(&reward, &finance, json!({})).await;
    let gifts = office.done(&list, &finance, json!({})).await;
    for (kind, code) in [
        ("achievements", "fleet_admiral"),
        ("badges", "admiral"),
        ("badges", "cadet"),
        ("rewards", "fleet_admiral"),
        ("rewards", "battle_hardened"),
    ] {
        assert_eq!(entry(&gifts, kind, code)["given"], true, "{kind} {code}");
    }
    assert_eq!(
        office.change(&give, &boss, json!({})).await,
        (409, json!("already_given"))
    );
}

/// Two requests at once cannot both use what is left of the limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_limit_holds_for_requests_at_the_same_moment() {
    let office = Office::open().await;
    let finance = office.staff("Finance", "finance").await;
    let ada = office.player("Ada").await;
    let start = office.dark_matter(&ada).await;
    let give = format!("POST /api/admin/users/{}/dark-matter", ada.id);
    let ask = || office.change(&give, &finance, json!({"amount": 4_000}));
    let answers = tokio::join!(ask(), ask(), ask(), ask());
    let waiting = [answers.0, answers.1, answers.2, answers.3]
        .iter()
        .filter(|(status, answer)| {
            assert_eq!(*status, 200, "{answer}");
            answer["waiting"] == true
        })
        .count();
    assert_eq!(waiting, 2);
    assert_eq!(office.dark_matter(&ada).await, start + 8_000);
}

/// ACT-021.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prices_in_real_money_are_for_finance_and_superadmins() {
    let office = Office::open().await;
    let finance = office.staff("Finance", "finance").await;
    let boss = office.staff("Boss", "superadmin").await;
    let pack = json!({"darkMatter": 500, "active": true, "prices": {"USD": 250}});
    let sale = json!({"type": "pack", "code": "dm-500", "currency": "USD", "price": 200,
                      "startsAt": now() - 60, "endsAt": now() + 3_600, "active": true});
    let code = json!({"kind": "percent", "area": "payment", "percent": 20, "startsAt": now() - 60,
                      "endsAt": now() + 3_600, "active": true});
    let limit = json!({"dailyMinor": 10_000, "monthlyMinor": 50_000, "reviewAboveMinor": 1_000});
    let changes = [
        ("PUT /api/admin/payments/packs/dm-500", pack),
        ("POST /api/admin/payments/sales", sale.clone()),
        ("PUT /api/admin/payments/codes/PAYLESS", code.clone()),
        ("PUT /api/admin/payments/limits/USD", limit),
        // The way through the shop is closed as well.
        ("POST /api/admin/promotions/sales", sale),
        ("PUT /api/admin/promotions/codes/PAYLESS", code.clone()),
    ];
    for role in ["game_master", "super_game_master"] {
        let master = office.staff(role, role).await;
        for (route, body) in &changes {
            assert_eq!(
                office.change(route, &master, body.clone()).await,
                (403, json!("permission_denied")),
                "{role} {route}"
            );
        }
    }
    for (route, body) in &changes[..4] {
        office.done(route, &finance, body.clone()).await;
    }
    office.done(changes[0].0, &boss, changes[0].1.clone()).await;
    // A code for payments does not become one that the shop's staff may change.
    let mut shop = code;
    shop["area"] = "shop".into();
    assert_eq!(
        office
            .change("PUT /api/admin/promotions/codes/PAYLESS", &boss, shop)
            .await,
        (409, json!("code_for_payments"))
    );
}

/// ACT-023. For each kind of price: whoever set it and their household do not
/// get it, everybody else does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_gains_from_a_price_they_set() {
    let office = Office::open().await;
    let boss = office.staff("Boss", "superadmin").await;
    let second = office
        .account("Second", "boss+second@example.test", None)
        .await;
    let ada = office.player("Ada").await;
    office
        .run("UPDATE staff_security_settings SET daily_grant_limit = 1000000")
        .await;
    let own = Err(PremiumShopError::Conflict("own_price"));
    let is_own = |result: Result<Value, PremiumShopError>| match result {
        Err(PremiumShopError::Conflict("own_price")) => true,
        Ok(_) => false,
        Err(other) => panic!("{other:?}"),
    };

    // An item, a sale and a code of the shop.
    assert!(!is_own(office.buy_item(&boss).await), "nobody set it");
    let item = "PATCH /api/admin/shop/items/booster-research";
    office.done(item, &boss, json!({"price": 1_000_000})).await;
    let set = "SELECT COUNT(*) FROM staff_prices WHERE kind = 'item'";
    assert_eq!(office.number(set).await, 0, "dearer is no favour");
    office.done(item, &boss, json!({"price": 5})).await;
    for (player, expected) in [(&boss, true), (&second, true), (&ada, false)] {
        assert_eq!(is_own(office.buy_item(player).await), expected);
    }
    let sale = json!({"type": "cosmetic", "code": "matrix-badge", "price": 7,
                      "startsAt": now() - 60, "endsAt": now() + 3_600, "active": true});
    office
        .done("POST /api/admin/promotions/sales", &boss, sale)
        .await;
    for (player, expected) in [(&boss, true), (&second, true), (&ada, false)] {
        office
            .run(&format!(
                "INSERT INTO matrix_progress(user_id,source,points) VALUES ({},'earlier',120)",
                player.id
            ))
            .await;
        assert_eq!(is_own(office.buy_cosmetic(player, 7).await), expected);
    }
    let code = json!({"kind": "dark_matter", "amount": 50, "maxUses": 10, "startsAt": now() - 60,
                      "endsAt": now() + 3_600, "active": true});
    office
        .done("PUT /api/admin/promotions/codes/GIFT", &boss, code)
        .await;
    for (player, expected) in [(&boss, true), (&second, true), (&ada, false)] {
        let used = office
            .database
            .redeem_promotion_code(player.id, &key(), "gift")
            .await;
        assert_eq!(is_own(used), expected);
    }

    // The Matrix.
    let configuration = office.database.promotion_configuration().await.unwrap();
    office
        .done(
            "PUT /api/admin/promotions/matrix",
            &boss,
            configuration["matrix"].clone(),
        )
        .await;
    for player in [&boss, &second, &ada] {
        office
            .run(&format!(
                "INSERT INTO matrix_progress (user_id, source, points) VALUES ({}, 'visit', 9000)
                 ON CONFLICT (user_id, source) DO UPDATE SET points = 9000",
                player.id
            ))
            .await;
    }
    assert_eq!(office.database.claim_matrix_level(boss.id, 1).await, own);
    assert_eq!(office.database.claim_matrix_level(second.id, 1).await, own);
    office.database.claim_matrix_level(ada.id, 1).await.unwrap();

    // The reward of an achievement: earned without it. A second person, who
    // approved it, gets nothing either.
    let other = office.staff("Other", "superadmin").await;
    let asked = office
        .done(
            "PATCH /api/admin/achievements/1",
            &boss,
            json!({"reward": {"type": "darkMatter", "amount": 700}}),
        )
        .await;
    let decide = format!("POST /api/admin/grants/{}/decision", asked["grantId"]);
    office.done(&decide, &other, json!({"approve": true})).await;
    for player in [&boss, &second, &other, &ada] {
        office
            .run(&format!(
                "SELECT note_game_event({}, 'fleets_sent', 'fleet:1')",
                player.id
            ))
            .await;
    }
    office.database.process_achievements().await.unwrap();
    for (player, expected) in [(&boss, 0), (&second, 0), (&other, 0), (&ada, 700)] {
        let earned = office
            .number(&format!(
                "SELECT COUNT(*) FROM user_achievements
                 WHERE user_id = {} AND achievement_id = 1 AND unlocked_at IS NOT NULL",
                player.id
            ))
            .await;
        assert_eq!(earned, 1);
        let paid = office
            .number(&format!(
                "SELECT COALESCE(SUM(amount), 0)::BIGINT FROM user_rewards WHERE user_id = {}",
                player.id
            ))
            .await;
        assert_eq!(paid, expected, "{}", player.id);
    }

    // A season, in which all of them have a place.
    for player in [&boss, &second, &ada] {
        office
            .run(&format!(
                "DELETE FROM player_scores WHERE user_id = {0};
                 INSERT INTO player_scores (user_id, total_score, economy_score)
                 VALUES ({0}, 500, 500)",
                player.id
            ))
            .await;
    }
    let season = json!({"name": "Spring", "category": "economy", "startsAtUnix": now(),
                        "endsAtUnix": now() + 900, "basis": "score",
                        "rewards": [{"toRank": 10, "darkMatter": 90}]});
    office
        .done("POST /api/admin/seasons/1", &boss, season)
        .await;
    // Staff have no rank. Whoever makes a season and then gives up the role has
    // one, but no reward.
    office
        .run(&format!(
            "DELETE FROM staff_role_grants WHERE user_id = {0};
             UPDATE users SET is_admin = FALSE WHERE id = {0}",
            boss.id
        ))
        .await;
    office.database.advance_seasons().await.unwrap();
    office
        .run(
            "UPDATE ladders SET start_time = start_time - INTERVAL '1 hour',
                    end_time = now() AT TIME ZONE 'UTC' - INTERVAL '1 second'",
        )
        .await;
    for _ in 0..3 {
        office.database.advance_seasons().await.unwrap();
    }
    for (player, expected) in [(&boss, 0), (&second, 0), (&ada, 90)] {
        let reward = office
            .number(&format!(
                "SELECT COALESCE(SUM(reward_dark_matter), 0)::BIGINT FROM ladder_entries
                 WHERE user_id = {}",
                player.id
            ))
            .await;
        assert_eq!(reward, expected, "{}", player.id);
        let placed = office
            .number(&format!(
                "SELECT COUNT(*) FROM ladder_entries WHERE user_id = {} AND rank IS NOT NULL",
                player.id
            ))
            .await;
        assert_eq!(placed, 1, "{}", player.id);
    }
}
