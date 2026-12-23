//! What a universe merge and an erasure do with the tables of the shop, the
//! payments, MCP, anti-cheat, joint attacks, achievements, promotions,
//! cosmetics, advertising and bots. A later table
//! that belongs to a player is added to [`seed`] and to one of the lists.

use platform_db::{
    CommunicationEvidenceKey, PrivacyAdminDecision, PrivacyAdminDecisionInput,
    PrivacyRequestCreateInput, PrivacyRequestType, UniverseActor, UniverseChange,
    UniverseCreateInput,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

/// A program that compares a moment gets the second it is in, never the next.
#[tokio::test]
async fn the_second_of_a_moment_is_rounded_down() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    for (moment, second) in [
        ("1970-01-01 00:01:00+00", 60),
        ("1970-01-01 00:01:00.5+00", 60),
        ("1970-01-01 00:01:00.999999+00", 60),
        ("1969-12-31 23:59:59.5+00", -1),
    ] {
        let found: i64 = client
            .query_one("SELECT unix_seconds($1::TEXT::TIMESTAMPTZ)", &[&moment])
            .await
            .unwrap()
            .get(0);
        assert_eq!(found, second, "{moment}");
    }
}

/// Gone with the account, whoever the row belonged to.
const ERASED: &[&str] = &[
    "acs_invitations",
    "ad_views",
    "ad_views_today",
    "alliance_depot_supplies",
    "antiabuse_access",
    "antiabuse_findings",
    "antiabuse_opinions",
    "antiabuse_passages",
    "antiabuse_request_days",
    "combat_report_shares",
    "gameplay_commands",
    "household_declarations",
    "matrix_claims",
    "matrix_progress",
    "mcp_calls",
    "mcp_commands",
    "mcp_connections",
    "mcp_refresh_tokens",
    "mcp_tokens",
    "player_cosmetics",
    "player_events",
    "player_ranking_history",
    "player_statistics",
    "premium_effects",
    "premium_gifts",
    "premium_purchases",
    "promotion_attempts",
    "score_check_differences",
    "staff_prices",
];

/// Stays under the number of the emptied account: financial records, and what
/// other players or staff share.
const KEPT: &[&str] = &[
    "ban_appeals",
    "combat_report_participants",
    "dark_matter_ledger",
    "mcp_approvals",
    "payment_differences",
    "payment_events",
    "payment_orders",
    "payment_refunds",
    "shop_discount_uses",
    "staff_grants",
];

/// Belongs to nobody in particular.
const OF_THE_GAME: &[&str] = &[
    "ad_campaigns",
    "ad_counts",
    "ad_networks",
    "alliance_ranking_history",
    "bot_turns",
    "bots",
    "promotion_codes",
    "shop_sales",
];

/// Two players, Anna and Ben, with a row about each of them in every table.
async fn seed(client: &Client, universe: i64) -> (i32, i32) {
    let mut ids = Vec::new();
    for name in ["Anna", "Ben"] {
        let name = format!("{name}{universe}");
        ids.push(
            client
                .query_one(
                    "INSERT INTO users (username, email, password_hash, universe_id, email_verified)
                     VALUES ($1::TEXT, lower($1::TEXT) || '@example.test', 'x', $2, TRUE) RETURNING id",
                    &[&name, &universe],
                )
                .await
                .unwrap()
                .get::<_, i32>(0),
        );
    }
    let (anna, ben) = (ids[0], ids[1]);
    client
        .batch_execute(&format!(
            "INSERT INTO research (user_id) VALUES ({anna}), ({ben}) ON CONFLICT DO NOTHING;
             INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             VALUES ({anna}, {universe}, 'A', 1, 1, 5), ({ben}, {universe}, 'B', 1, 1, 6);
             INSERT INTO alliances (name, tag, founder_id)
             VALUES ('Union {universe}', 'U{universe}', {ben});
             INSERT INTO alliance_ranking_history
             SELECT id, current_date, 1, 1, 1, 1, 1, 1, 1, 1, 1 FROM alliances
             WHERE founder_id = {ben};
             INSERT INTO score_checks (checked_on, players)
             VALUES (current_date - {universe}::INTEGER, 2);
             INSERT INTO users (username, email, password_hash, universe_id, is_bot)
             VALUES ('Vega{universe} [BOT]', 'vega{universe}@bots.invalid', '!', {universe}, TRUE);
             INSERT INTO bots (user_id, personality, difficulty, seed, active_from_hour,
                               active_hours, actions_per_hour, created_by)
             SELECT id, 'miner', 5, 1, 0, 24, 6, {ben} FROM users
             WHERE is_bot AND universe_id = {universe};
             INSERT INTO bot_turns (user_id, turn, kind, action_key, action, why)
             SELECT id, 1, 'build', 'x', '{{}}', 'test' FROM users
             WHERE is_bot AND universe_id = {universe};
             INSERT INTO promotion_codes (code, kind, area, percent, starts_at, ends_at)
             VALUES ('CODE-{universe}', 'percent', 'shop', 10, now(), now() + INTERVAL '1 day');
             INSERT INTO shop_sales (target_kind, target_code, price, starts_at, ends_at)
             VALUES ('item', 'sale-{universe}', 5, now(), now() + INTERVAL '1 day');
             INSERT INTO ad_networks (name, privacy_url, hosts)
             VALUES ('Network {universe}', 'https://ads.example/privacy', '{{ads.example}}');
             INSERT INTO ad_campaigns (name, starts_at, placements, daily_cap, network_id,
                                       frame_url, frame_host)
             SELECT name, now(), '{{footer}}', 3, id, 'https://ads.example/', 'ads.example'
             FROM ad_networks WHERE name = 'Network {universe}';
             INSERT INTO ad_counts (campaign_id, day, placement, shown)
             SELECT id, current_date, 'footer', 2 FROM ad_campaigns
             WHERE name = 'Network {universe}';"
        ))
        .await
        .unwrap();
    for (own, other) in [(anna, ben), (ben, anna)] {
        client
            .batch_execute(&purchases(universe, own, other))
            .await
            .unwrap();
        client
            .batch_execute(&assistants_and_cases(universe, own, other))
            .await
            .unwrap();
        client
            .batch_execute(&battles_and_progress(universe, own, other))
            .await
            .unwrap();
        client
            .batch_execute(&offers_and_ads(universe, own))
            .await
            .unwrap();
    }
    (anna, ben)
}

fn purchases(universe: i64, own: i32, other: i32) -> String {
    format!(
        "INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind, reason)
         VALUES ({universe}, {own}, 700, 0, 'staff_adjustment', 'About the person');
         INSERT INTO payment_orders (reference, universe_id, shard_id, user_id, command_id, pack_code,
                dark_matter, amount_minor, currency, provider, mode, record, country)
         VALUES ('{universe}-{own}', {universe}, 'local', {own}, 'order-{own}-x', 'dm-500', 500, 299,
                'USD', 'stripe', 'test', '{{}}', 'PT');
         INSERT INTO payment_events (provider, event_key, notice, order_id)
         SELECT 'stripe', 'event-{own}', '{{}}', id FROM payment_orders WHERE user_id = {own};
         INSERT INTO payment_refunds (order_id, amount_minor, reason)
         SELECT id, 1, 'x' FROM payment_orders WHERE user_id = {own};
         INSERT INTO payment_differences (provider, order_id, subject, kind)
         SELECT 'stripe', id, 'subject-{own}', 'x' FROM payment_orders WHERE user_id = {own};
         INSERT INTO premium_purchases (user_id, command_id, item_code, recipient_id, item, price)
         VALUES ({own}, 'own-{own}-xxx', 'booster-research', NULL, '{{}}', 5),
                ({own}, 'gift-{own}-xxx', 'booster-research', {other}, '{{}}', 5),
                ({own}, 'gone-{own}-xxx', 'booster-research', {other}, '{{}}', 5);
         INSERT INTO premium_effects (user_id, purchase_id, item_code, effect_group, effects,
                                      starts_at, ends_at)
         SELECT user_id, id, item_code, 'research', '{{}}', now(), now() + INTERVAL '1 day'
         FROM premium_purchases WHERE user_id = {own} AND recipient_id IS NULL;
         INSERT INTO premium_gifts (purchase_id, sender_id, recipient_id, state, expires_at, decided_at)
         SELECT id, user_id, recipient_id,
                CASE WHEN command_id LIKE 'gone%' THEN 'declined' ELSE 'sent' END,
                now() + INTERVAL '10 days', CASE WHEN command_id LIKE 'gone%' THEN now() END
         FROM premium_purchases WHERE user_id = {own} AND recipient_id IS NOT NULL;"
    )
}

fn offers_and_ads(universe: i64, own: i32) -> String {
    format!(
        "INSERT INTO gameplay_commands (user_id, command_id, universe_id, fingerprint, answer)
         VALUES ({own}, 'build-{own}', {universe}, sha256('x'), '{{}}');
         INSERT INTO staff_grants (requested_by, universe_id, player_id, action, permission,
                                   dark_matter, reason, status)
         VALUES (900000, {universe}, {own}, 'player.dark_matter', 'payments:refund', 5, 'x', 'done');
         INSERT INTO staff_prices (kind, thing, staff_id) VALUES ('pack', 'dm-500', {own});
         INSERT INTO player_cosmetics (user_id, cosmetic_code, kind, source, worn)
         VALUES ({own}, 'comet-avatar', 'avatar', 'purchase', TRUE);
         INSERT INTO matrix_progress (user_id, source, points) VALUES ({own}, 'visit', 10);
         INSERT INTO matrix_claims (user_id, level) VALUES ({own}, 1);
         INSERT INTO promotion_attempts (user_id) VALUES ({own});
         INSERT INTO shop_discount_uses (user_id, code_id, command_id, purchase_id, state)
         SELECT {own}, code.id, 'use-{own}', purchase.id, 'used'
         FROM promotion_codes AS code, premium_purchases AS purchase
         WHERE code.code = 'CODE-{universe}' AND purchase.command_id = 'own-{own}-xxx';
         INSERT INTO ad_views_today (user_id, campaign_id, day, shown)
         SELECT {own}, id, current_date, 1 FROM ad_campaigns WHERE name = 'Network {universe}';
         INSERT INTO ad_views (user_id, campaign_id, placement)
         SELECT {own}, id, 'footer' FROM ad_campaigns WHERE name = 'Network {universe}';"
    )
}

fn assistants_and_cases(universe: i64, own: i32, other: i32) -> String {
    // Any 32 bytes that differ between players and uses.
    let digest = |use_: &str| format!("sha256('{use_}-{own}')");
    let (secret, code, refresh, network) = (
        digest("secret"),
        digest("code"),
        digest("refresh"),
        digest("network"),
    );
    format!(
        "INSERT INTO mcp_tokens (universe_id, user_id, server, name, secret_digest, scopes,
                                 auth_epoch_at_issue, expires_at)
         VALUES ({universe}, {own}, 'player', 'x', {secret}, '{{galaxy:read}}', 0,
                 now() + INTERVAL '1 day');
         INSERT INTO mcp_calls (server, universe_id, user_id, token_id, tool, arguments, decision,
                                reason)
         SELECT 'player', universe_id, user_id, id, 'get_galaxy', '{{}}', 'allow', 'rule'
         FROM mcp_tokens WHERE user_id = {own};
         INSERT INTO mcp_commands (user_id, command_id, universe_id, call_id, tool, fingerprint,
                                   arguments)
         SELECT {own}, 'command-{own}', {universe}, id, 'send_fleet', sha256('x'), '{{}}'
         FROM mcp_calls WHERE user_id = {own};
         INSERT INTO mcp_approvals (universe_id, user_id, tool, permission, command_id, arguments,
                                    status, decided_by, decided_at)
         VALUES ({universe}, {own}, 'ban_player', 'user:ban', 'command-{own}', '{{}}', 'done',
                 {other}, now());
         INSERT INTO mcp_connections (token_id, client_id, redirect_uri, resource, code_digest,
                                      code_challenge, code_expires_at)
         SELECT id, 'https://client.example/', 'https://client.example/', 'https://mcp.example/mcp',
                {code}, repeat('a', 43), now()
         FROM mcp_tokens WHERE user_id = {own};
         INSERT INTO mcp_refresh_tokens (secret_digest, token_id, expires_at)
         SELECT {refresh}, id, now() FROM mcp_tokens WHERE user_id = {own};
         INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
         VALUES ({universe}, 'anticheat', {own}, {own});
         INSERT INTO antiabuse_findings (universe_id, user_id, other_id, rule_key, rule_version,
                severity, action, is_trial, evidence, covers_until, case_id)
         SELECT {universe}, {own}, {other}, 'pushing', 0, 3, 'flag', FALSE, '{{}}', now(), id
         FROM moderation_cases WHERE accused_id = {own};
         INSERT INTO antiabuse_opinions (case_id, command_id, provider, model, facts)
         SELECT id, 'opinion-{own}', 'x', 'x', '{{}}' FROM moderation_cases WHERE accused_id = {own};
         INSERT INTO antiabuse_access (user_id, universe_id, day, network_digest, device_digest)
         VALUES ({own}, {universe}, current_date, {network}, '');
         INSERT INTO antiabuse_passages (from_id, to_id, way, at, value)
         VALUES ({own}, {other}, 'trade', now(), 5);
         INSERT INTO antiabuse_request_days (user_id, day, orders) VALUES ({own}, current_date, 5);
         INSERT INTO household_declarations (user_id, universe_id, declared_name)
         SELECT {own}, {universe}, lower(username) FROM users WHERE id = {other};
         INSERT INTO account_suspensions (user_id, reason, suspended_by, is_active)
         VALUES ({own}, 'x', {other}, FALSE);
         INSERT INTO ban_appeals (ban_id, user_id, universe_id, appeal_text)
         SELECT id, user_id, {universe}, 'I am innocent' FROM account_suspensions
         WHERE user_id = {own};"
    )
}

fn battles_and_progress(universe: i64, own: i32, other: i32) -> String {
    format!(
        "INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy,
                planet_system, planet_position, rounds, winner, attacker_losses, defender_losses)
         VALUES ({universe}, {own}, {other}, 1, 1, 1, '[]', 'attacker', '{{}}', '{{}}');
         INSERT INTO combat_report_participants (report_id, side, slot, user_id, technology, forces,
                                                 losses, cargo_capacity, cargo_kept)
         SELECT id, side, 0, person, '{{}}', '{{}}', '{{}}', 0, 0
         FROM combat_reports,
              (VALUES ('attacker', {own}), ('defender', {other})) AS part (side, person)
         WHERE attacker_id = {own};
         INSERT INTO combat_report_shares (report_id, shared_by, alliance_id, universe_id)
         SELECT report.id, {own}, alliances.id, {universe} FROM combat_reports AS report, alliances
         WHERE report.attacker_id = {own} AND alliances.founder_id IN ({own}, {other});
         ALTER TABLE fleets DISABLE TRIGGER USER;
         INSERT INTO fleets (user_id, universe_id, mission_type, origin_planet_id, target_galaxy,
                target_system, target_position, arrival_time, ships, status, resolution_seed,
                request_fingerprint, command_id, origin_galaxy, origin_system, origin_position,
                departed_at, unadjusted_arrives_at, arrives_at, returns_at, phase_due_at)
         SELECT user_id, universe_id, 'attack', id, 1, 2, 3, now(), '{{}}', 'legacy_unclassified',
                sha256('a'), sha256('b'), 'fleet-{own}', 1, 1, 5, now(), now(), now(), now(), now()
         FROM planets WHERE user_id = {own};
         ALTER TABLE fleets ENABLE TRIGGER USER;
         INSERT INTO acs_groups (creator_id, universe_id, target_galaxy, target_system,
                                 target_position, status)
         VALUES ({own}, {universe}, 1, 1, 1, 'cancelled');
         INSERT INTO acs_invitations (group_id, user_id, invited_by)
         SELECT id, {other}, {own} FROM acs_groups WHERE creator_id = {own};
         INSERT INTO alliance_depot_supplies (host_user_id, guest_user_id, planet_id, fleet_id,
                                              command_id, deuterium, hold_seconds)
         SELECT {other}, {own}, origin_planet_id, id, 'supply', 5, 60
         FROM fleets WHERE user_id = {own};
         INSERT INTO player_events (user_id, stat, source, amount)
         VALUES ({own}, 'battles_won', 'test', 1);
         INSERT INTO player_statistics (user_id, stat, value) VALUES ({own}, 'test', 1);
         INSERT INTO player_ranking_history (user_id, taken_on, total_score, economy_score,
                                             research_score, military_score)
         VALUES ({own}, current_date, 1, 1, 0, 0);
         INSERT INTO score_check_differences (check_id, user_id, category, stored, recounted)
         SELECT max(id), {own}, 'economy', 1, 2 FROM score_checks;"
    )
}

/// Every row without the universe, which is the only thing a merge changes.
async fn contents(client: &Client, table: &str) -> Vec<String> {
    client
        .query(
            &format!(
                "SELECT (to_jsonb(entry) - 'universe_id')::TEXT AS text
                 FROM {table} AS entry ORDER BY text"
            ),
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

async fn count(client: &Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).await.expect(sql).get(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_carries_the_rows_of_every_table() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let actor = UniverseActor {
        user_id: 7,
        universe_id: Some(1),
    };
    let mut universes = Vec::new();
    for name in ["Source", "Target"] {
        let input = UniverseCreateInput {
            name: name.to_string(),
            speed: 1,
            registration_open: true,
            seed: Some(42),
        };
        let id = database.create_universe(input, actor).await.unwrap().id;
        seed(&client, id).await;
        for next in [
            game_universe::UniverseState::Online,
            game_universe::UniverseState::Maintenance,
        ] {
            let notice = game_universe::LocalizedText::new();
            database
                .change_universe(id, UniverseChange::State { next, notice }, actor)
                .await
                .unwrap();
        }
        universes.push(id);
    }
    let (source, target) = (universes[0], universes[1]);
    let tables = [ERASED, KEPT, OF_THE_GAME].concat();
    let mut before = Vec::new();
    for table in &tables {
        let rows = contents(&client, table).await;
        assert!(rows.len() >= 2, "{table} has no row of each universe");
        before.push(rows);
    }

    let plan = database.plan_universe_merge(source, target).await.unwrap();
    database
        .merge_universes(source, target, &plan.digest, actor)
        .await
        .unwrap();

    for (table, before) in tables.iter().zip(before) {
        assert_eq!(contents(&client, table).await, before, "{table}");
        let has_universe = count(
            &client,
            &format!(
                "SELECT COUNT(*) FROM pg_attribute WHERE attrelid = '{table}'::REGCLASS
                 AND attname = 'universe_id' AND NOT attisdropped"
            ),
        )
        .await;
        if has_universe == 1 {
            let elsewhere =
                format!("SELECT COUNT(*) FROM {table} WHERE universe_id IS DISTINCT FROM {target}");
            assert_eq!(count(&client, &elsewhere).await, 0, "{table}");
        }
    }
    let balances = "SELECT COUNT(*) FROM users WHERE dark_matter <> COALESCE(
        (SELECT SUM(amount) FROM dark_matter_ledger WHERE user_id = users.id), 0)";
    assert_eq!(count(&client, balances).await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_erasure_reaches_the_rows_of_every_table() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (anna, ben) = seed(&client, 1).await;
    let request = database
        .create_privacy_request(PrivacyRequestCreateInput {
            universe_id: 1,
            user_id: anna,
            request_type: PrivacyRequestType::Erasure,
            idempotency_key: "new-tables".to_string(),
            request_source: "integration_test".to_string(),
            requester_ip_digest: None,
            encrypted_payload: None,
            erasure_cooling_off_seconds: Some(0),
        })
        .await
        .unwrap();
    for name in ["StaffOne", "StaffTwo"] {
        let admin_user_id: i32 = client
            .query_one(
                "INSERT INTO users (username, email, password_hash, universe_id)
                 VALUES ($1::TEXT, $1::TEXT || '@example.test', 'x', 1) RETURNING id",
                &[&name],
            )
            .await
            .unwrap()
            .get(0);
        db.grant_staff_role(admin_user_id, "superadmin").await;
        database
            .record_privacy_admin_decision(PrivacyAdminDecisionInput {
                universe_id: 1,
                request_id: request.id,
                admin_user_id,
                decision: PrivacyAdminDecision::Approve,
                reason_code: "test".to_string(),
            })
            .await
            .unwrap();
    }
    let job = database
        .claim_privacy_jobs("worker", Some(1), 1, 60)
        .await
        .unwrap()[0]
        .id;
    let key = CommunicationEvidenceKey::new(vec![90; 32]).unwrap();
    database
        .complete_privacy_erasure_job(job, "worker", &key)
        .await
        .unwrap();

    // Every column of these tables that refers to an account.
    for table in ERASED {
        let columns = client
            .query(
                "SELECT attribute.attname::TEXT FROM pg_attribute AS attribute
                 WHERE attribute.attrelid = $1::TEXT::REGCLASS AND NOT attisdropped
                   AND attribute.attname IN ('user_id', 'other_id', 'invited_by', 'host_user_id',
                                             'guest_user_id', 'sender_id', 'recipient_id')",
                &[table],
            )
            .await
            .unwrap();
        for column in columns {
            let column: String = column.get(0);
            // The one open gift is the sender's money, which comes back.
            let except = if *table == "premium_gifts" {
                " AND NOT (state = 'sent' AND expires_at <= now())"
            } else {
                ""
            };
            let left = format!("SELECT COUNT(*) FROM {table} WHERE {column} = {anna}{except}");
            assert_eq!(count(&client, &left).await, 0, "{table}.{column}");
        }
    }
    // The rows that name an account only over another table.
    for sql in [
        "SELECT COUNT(*) FROM mcp_connections WHERE token_id NOT IN (SELECT id FROM mcp_tokens)",
        "SELECT COUNT(*) FROM dark_matter_ledger WHERE reason IS NOT NULL AND user_id = $",
        "SELECT COUNT(*) FROM ban_appeals WHERE appeal_text IS NOT NULL AND user_id = $",
        "SELECT COUNT(*) FROM antiabuse_opinions JOIN moderation_cases ON moderation_cases.id = case_id
         WHERE accused_id = $",
        "SELECT COUNT(*) FROM household_declarations WHERE declared_name = 'anna1'",
    ] {
        let sql = sql.replace('$', &anna.to_string());
        assert_eq!(count(&client, &sql).await, 0, "{sql}");
    }
    // A used code stays used, by nobody in particular.
    for (condition, expected) in [
        (format!("user_id = {anna}"), 0),
        ("user_id IS NULL AND command_id IS NULL".to_string(), 1),
        (format!("user_id = {ben}"), 1),
    ] {
        let sql = format!("SELECT COUNT(*) FROM shop_discount_uses WHERE {condition}");
        assert_eq!(count(&client, &sql).await, expected, "{condition}");
    }
    // The financial records are there, and the balance still is their sum.
    for (sql, expected) in [
        ("SELECT COUNT(*) FROM payment_orders", 2),
        (
            "SELECT SUM(amount)::BIGINT FROM dark_matter_ledger WHERE user_id = $",
            700,
        ),
        ("SELECT dark_matter::BIGINT FROM users WHERE id = $", 700),
    ] {
        let sql = sql.replace('$', &anna.to_string());
        assert_eq!(count(&client, &sql).await, expected, "{sql}");
    }
    // Ben keeps what is his own.
    for table in [
        "premium_purchases",
        "premium_effects",
        "mcp_tokens",
        "mcp_calls",
        "antiabuse_access",
        "antiabuse_request_days",
        "player_statistics",
        "player_events",
        "player_cosmetics",
        "matrix_progress",
        "matrix_claims",
        "promotion_attempts",
        "ad_views",
        "ad_views_today",
    ] {
        let kept = format!("SELECT COUNT(*) FROM {table} WHERE user_id = {ben}");
        assert!(count(&client, &kept).await > 0, "{table}");
    }
    let reason = format!(
        "SELECT COUNT(*) FROM dark_matter_ledger WHERE user_id = {ben} AND reason IS NOT NULL"
    );
    assert_eq!(count(&client, &reason).await, 1);
}
