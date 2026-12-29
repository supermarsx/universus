//! Anti-cheat on PostgreSQL with real flights and real trades: from play to
//! finding, case, ban and appeal.

mod fleet_support;

use fleet_support::{Player, World};
use platform_db::{
    AntiabusePass, Database, LiveAudience, StaffActor, StaffChange, StaffError, StaffRequest,
    UniverseActor, UniverseChange,
};
use serde_json::{json, Value};

const HOME: [u8; 32] = [7; 32];

/// Here staff confirm every gift the moment it is found and let the ban follow,
/// so that a few of them ban.
async fn world() -> World {
    let world = default_world().await;
    severe_pushing(&world).await;
    run(
        &world,
        "CREATE FUNCTION staff_confirm_at_once() RETURNS TRIGGER LANGUAGE plpgsql AS $$
         BEGIN
             NEW.verdict := 'confirmed';
             NEW.verdict_reason := 'test';
             NEW.judged_at := now();
             NEW.ban_released_at := now();
             RETURN NEW;
         END $$;
         CREATE TRIGGER staff_confirm_at_once BEFORE INSERT ON antiabuse_findings
             FOR EACH ROW WHEN (NEW.rule_key = 'pushing' AND NOT NEW.is_trial)
             EXECUTE FUNCTION staff_confirm_at_once();",
    )
    .await;
    world
}

/// Orders at equal pauses for longer than any person stays awake.
async fn clockwork(world: &World, player: &Player) {
    run(
        world,
        &format!(
            "INSERT INTO research_queue (user_id, planet_id, research_type, level, start_time,
                    end_time, metal_cost, crystal_cost, deuterium_cost, status)
             SELECT {}, {}, 'energy_technology', 1, at, at + INTERVAL '1 second', 0, 0, 0,
                    'completed'
             FROM (SELECT (now() AT TIME ZONE 'UTC') - i * INTERVAL '10 minutes' AS at
                   FROM generate_series(1, 330) AS i) AS moment",
            player.user_id, player.planet_id
        ),
    )
    .await;
}

/// Every gift that is large enough opens a case.
async fn severe_pushing(world: &World) {
    run(
        world,
        &format!(
            "INSERT INTO antiabuse_rule_versions
                (rule_key, version, mode, action, severity, window_hours, params, reason)
             SELECT 'pushing', COALESCE(MAX(version), 0) + 1, 'active', 'flag', 3, 24, '{}', 'test'
             FROM antiabuse_rule_versions WHERE rule_key = 'pushing'",
            json!(game_antiabuse::Rule::default_for(game_antiabuse::RuleKey::Pushing).params)
        ),
    )
    .await;
}

/// With the rules as they are delivered.
async fn default_world() -> World {
    let world = World::create().await;
    score(&world, &world.attacker, 2_000).await;
    score(&world, &world.defender, 9_000).await;
    score(&world, &world.outsider, 9_000).await;
    world
}

async fn score(world: &World, player: &Player, points: i64) {
    run(
        world,
        &format!(
            "INSERT INTO player_scores (user_id, total_score) VALUES ({0}, {points})
             ON CONFLICT (user_id) DO UPDATE SET total_score = {points}",
            player.user_id
        ),
    )
    .await;
}

async fn run(world: &World, sql: &str) {
    world.client.batch_execute(sql).await.unwrap();
}

async fn text(world: &World, sql: &str) -> String {
    world
        .client
        .query_one(&format!("SELECT ({sql})::TEXT"), &[])
        .await
        .unwrap()
        .get::<_, Option<String>>(0)
        .unwrap_or_default()
}

/// Everything the scan looks at happened longer ago. The game itself cannot
/// change when a fleet arrived, so its guard is off for a moment.
async fn time_passes(world: &World, hours: i32) {
    run(
        world,
        &format!(
            "ALTER TABLE fleets DISABLE TRIGGER USER;
             UPDATE fleets SET arrival_resolved_at = arrival_resolved_at - INTERVAL '{hours} hours';
             ALTER TABLE fleets ENABLE TRIGGER USER;
             UPDATE antiabuse_findings SET covers_until = covers_until - INTERVAL '{hours} hours';
             UPDATE antiabuse_scan_state SET looked_at = looked_at - INTERVAL '{hours} hours',
                    pass_from = pass_from - INTERVAL '{hours} hours',
                    pass_until = pass_until - INTERVAL '{hours} hours'"
        ),
    )
    .await;
}

/// A transport that is launched, flies and unloads, seven hours after the last.
async fn send(world: &World, from: &Player, to: &Player, metal: i64) {
    time_passes(world, 7).await;
    world.stock(from.planet_id, "large_cargo = 100").await;
    let mut input = world.mission(
        &platform_auth::generate_secure_id()[..20],
        "transport",
        "planet",
        &[("large_cargo", 50)],
    );
    input.user_id = from.id.clone();
    input.origin_planet_id = from.planet_id.to_string();
    (
        input.target_galaxy,
        input.target_system,
        input.target_position,
    ) = to.coordinates;
    input.cargo_metal = metal;
    world.launch(input).await.unwrap();
    world.make_due().await;
    world.tick().await;
}

async fn pass(world: &World) -> AntiabusePass {
    world.database.antiabuse_pass().await.unwrap()
}

/// Three gifts, of which each is more than half a day of production.
async fn push_three_times(world: &World) {
    send(world, &world.attacker, &world.defender, 100_000).await;
    send(world, &world.attacker, &world.outsider, 100_000).await;
    pass(world).await;
    send(world, &world.attacker, &world.defender, 100_000).await;
}

async fn set_rule(world: &World, key: &str, mode: &str, action: &str, hours: Option<i32>) {
    let hours = hours.map_or("NULL".to_string(), |hours| hours.to_string());
    let rule = game_antiabuse::RuleKey::parse(key).unwrap();
    let params = json!(game_antiabuse::Rule::default_for(rule).params);
    let severity = if key == "shared_access" { 2 } else { 3 };
    run(
        world,
        &format!(
            "INSERT INTO antiabuse_rule_versions
                (rule_key, version, mode, action, severity, window_hours, ban_hours, params, reason)
             SELECT '{key}', COALESCE(MAX(version), 0) + 1, '{mode}', '{action}', {severity}, 720,
                    {hours}, '{params}', 'test'
             FROM antiabuse_rule_versions WHERE rule_key = '{key}'"
        ),
    )
    .await;
}

async fn ban_notices(world: &World, player: &Player) -> usize {
    world
        .notices(player)
        .await
        .iter()
        .filter(|(_, facts)| facts["event"] == "account_banned")
        .count()
}

async fn staff(world: &World, player: &Player, role: &str) -> StaffActor {
    world.db.grant_staff_role(player.user_id, role).await;
    let session = platform_auth::generate_secure_id();
    sign_in(world, &world.database, player.user_id, &session, None).await;
    world.db.open_staff_session(&session).await;
    StaffActor::session(player.user_id, &session, None)
}

async fn sign_in(
    _: &World,
    database: &Database,
    user_id: i32,
    session: &str,
    network: Option<[u8; 32]>,
) {
    database
        .create_auth_session(platform_db::AuthSessionCreateInput {
            account_id: user_id.to_string(),
            session_id: session.to_string(),
            family_id: platform_auth::generate_secure_id(),
            refresh_token_digest: platform_auth::refresh_token_digest(session).to_vec(),
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: None,
            ip_digest: network.map(|digest| digest.to_vec()),
            user_agent_digest: network.map(|_| vec![9; 32]),
            account_throttle_digest: vec![1; 32],
        })
        .await
        .unwrap();
}

async fn change(
    world: &World,
    actor: &StaffActor,
    change: StaffChange,
) -> Result<Value, StaffError> {
    world
        .database
        .staff_change(
            actor,
            &StaffRequest {
                command_id: platform_auth::generate_secure_id()[..24].to_string(),
                reason: Some("We looked at it again".to_string()),
                change,
            },
        )
        .await
}

/// ANT-003, ANT-005, ANT-006: three violations ban once, with notice, rule,
/// evidence, case and audit entry. ACT-003: the ban ends by itself.
#[tokio::test(flavor = "multi_thread")]
async fn crossing_the_threshold_bans_tells_and_logs_and_the_ban_ends_by_itself() {
    let world = world().await;
    push_three_times(&world).await;
    let done = pass(&world).await;
    assert_eq!((done.findings, done.bans), (1, 1), "{done:?}");
    let id = world.attacker.user_id;
    let ban = world
        .database
        .active_ban(&id.to_string())
        .await
        .unwrap()
        .unwrap();
    let hours = (ban.ends_at_unix.unwrap() - ban.started_at_unix) as f64 / 3_600.0;
    assert!((71.9..72.1).contains(&hours), "{hours}");
    assert!(!ban.reason.contains("Settler") && !ban.reason.chars().any(|c| c.is_ascii_digit()));
    assert_eq!(ban_notices(&world, &world.attacker).await, 1);
    assert_eq!(ban_notices(&world, &world.defender).await, 0);

    let stored = world
        .client
        .query_one(
            "SELECT rule_key, rule_version, evidence, case_id,
                    (SELECT accused_id FROM moderation_cases WHERE id = case_id) AS accused
             FROM account_suspensions WHERE user_id = $1",
            &[&id],
        )
        .await
        .unwrap();
    assert_eq!(stored.get::<_, &str>("rule_key"), "repeated_violations");
    assert_eq!(stored.get::<_, i32>("rule_version"), 0);
    assert_eq!(stored.get::<_, i32>("accused"), id, "linked to the case");
    let evidence: Value = stored.get("evidence");
    assert_eq!(evidence["findings"].as_array().unwrap().len(), 3);
    assert_eq!(evidence["findings"][0]["ruleKey"], "pushing");
    assert_eq!(evidence["findings"][0]["evidence"]["sentValue"], 200_000);
    assert_eq!(evidence["rule"]["params"]["violations"], 3);
    assert_eq!(
        text(
            &world,
            "SELECT action || ' ' || source || ' ' || target_id || ' ' || (after_state->>'rule')
             FROM staff_audit_log ORDER BY id DESC LIMIT 1"
        )
        .await,
        format!("player.ban rule {id} repeated_violations")
    );

    // Time passes.
    run(
        &world,
        "UPDATE account_suspensions SET suspended_at = suspended_at - INTERVAL '4 days',
                expires_at = expires_at - INTERVAL '4 days'",
    )
    .await;
    assert_eq!(world.database.end_expired_bans(10).await.unwrap(), 1);
    assert_eq!(
        world.database.active_ban(&id.to_string()).await.unwrap(),
        None
    );
    assert_eq!(
        text(&world, "SELECT ended_by FROM account_suspensions").await,
        "time"
    );
}

/// A restart, or two workers, never ban or tell anybody twice, and the end of a
/// ban does not bring its evidence back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_workers_and_restarts_ban_and_tell_once() {
    let world = world().await;
    push_three_times(&world).await;
    let mut workers = Vec::new();
    for _ in 0..6 {
        // A process of its own.
        let database = world.db.database();
        workers.push(tokio::spawn(async move {
            let mut bans = 0;
            for _ in 0..4 {
                bans += database.antiabuse_pass().await.unwrap().bans;
            }
            bans
        }));
    }
    let mut bans = 0;
    for worker in workers {
        bans += worker.await.unwrap();
    }
    assert_eq!(bans, 1);
    assert_eq!(ban_notices(&world, &world.attacker).await, 1);
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM antiabuse_findings")
            .await,
        3
    );
    assert_eq!(
        world.number("SELECT COUNT(*) FROM moderation_cases").await,
        1
    );

    // Stopped between the ban and its link to the case.
    run(&world, "UPDATE account_suspensions SET case_id = NULL").await;
    pass(&world).await;
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM account_suspensions WHERE case_id IS NOT NULL")
            .await,
        1
    );
    run(
        &world,
        "UPDATE account_suspensions SET expires_at = now() - INTERVAL '1 second'",
    )
    .await;
    world.database.end_expired_bans(10).await.unwrap();
    assert_eq!(pass(&world).await.bans, 0, "the same evidence bans once");
    assert_eq!(ban_notices(&world, &world.attacker).await, 1);
}

/// A worker that dies at any moment leaves nothing half done.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_may_die_at_any_moment() {
    let world = world().await;
    push_three_times(&world).await;
    for round in 0..12 {
        let database = world.db.database();
        let step = tokio::spawn(async move { database.antiabuse_pass().await });
        tokio::time::sleep(std::time::Duration::from_millis(round * 6)).await;
        world
            .client
            .query(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                 WHERE datname = current_database() AND pid <> pg_backend_pid()
                   AND backend_type = 'client backend' AND state <> 'idle'",
                &[],
            )
            .await
            .unwrap();
        let _ = step.await.unwrap();
    }
    world.db.database().antiabuse_pass().await.unwrap();
    world.db.database().antiabuse_pass().await.unwrap();
    assert_eq!(ban_notices(&world, &world.attacker).await, 1);
    assert_eq!(
        text(
            &world,
            "SELECT COUNT(*) || ' ' || COUNT(case_id) FROM account_suspensions"
        )
        .await,
        "1 1"
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM antiabuse_findings")
            .await,
        3
    );
}

/// ANT-003 with the production the game itself computes, loans, and beginners.
#[tokio::test(flavor = "multi_thread")]
async fn honest_transports_are_not_pushing() {
    let world = world().await;
    let nothing = |found: AntiabusePass| assert_eq!(found, AntiabusePass::default());
    // More than half a day for a new planet, little for a grown one.
    run(
        &world,
        &format!(
            "UPDATE planets SET metal_mine = 25, solar_plant = 30, metal_storage = 15,
                    last_resource_update = clock_timestamp() WHERE id = {}",
            world.attacker.planet_id
        ),
    )
    .await;
    send(&world, &world.attacker, &world.defender, 20_000).await;
    nothing(pass(&world).await);
    run(&world, "UPDATE planets SET metal_mine = 0").await;

    // Given back, before anybody looked.
    send(&world, &world.defender, &world.attacker, 20_000).await;
    score(&world, &world.defender, 500).await;
    nothing(pass(&world).await);

    // Too small to matter.
    send(&world, &world.defender, &world.outsider, 100_000).await;
    nothing(pass(&world).await);

    // Help for somebody weaker is looked at and never bans.
    for _ in 0..4 {
        send(&world, &world.attacker, &world.defender, 100_000).await;
        assert_eq!(pass(&world).await.findings, 1);
    }
    assert_eq!(
        text(
            &world,
            "SELECT string_agg(DISTINCT severity::TEXT, ',') FROM antiabuse_findings"
        )
        .await,
        "1"
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM account_suspensions")
            .await,
        0
    );
}

/// ANT-007, ANT-008: a family, a school and a mobile network.
#[tokio::test(flavor = "multi_thread")]
async fn players_who_share_an_address_are_flagged_and_never_banned() {
    let world = world().await;
    let two = [world.attacker.user_id, world.defender.user_id];
    for _ in 0..20 {
        for id in two {
            let session = platform_auth::generate_secure_id();
            sign_in(&world, &world.database, id, &session, Some(HOME)).await;
        }
        assert_eq!(pass(&world).await.bans, 0);
        // The next day.
        run(
            &world,
            "DELETE FROM auth_sessions;
             UPDATE antiabuse_access SET day = day - 1001;
             UPDATE antiabuse_access SET day = day + 1000",
        )
        .await;
    }
    // Once for the pair, about the younger account. It is a note.
    assert_eq!(
        text(
            &world,
            "SELECT string_agg(user_id || ' ' || other_id || ' ' || severity, ',')
             FROM antiabuse_findings"
        )
        .await,
        format!("{} {} 2", two[1], two[0])
    );
    assert_eq!(
        world.number("SELECT COUNT(*) FROM moderation_cases").await,
        0
    );
    // However often, and with whatever else is found, it never counts.
    run(
        &world,
        "INSERT INTO antiabuse_findings (universe_id, user_id, other_id, rule_key, rule_version,
                severity, action, is_trial, evidence, covers_until, case_id)
         SELECT universe_id, user_id, other_id, rule_key, 0, 2, 'flag', FALSE, '{}',
                now() - i * INTERVAL '1 hour', case_id
         FROM antiabuse_findings, generate_series(1, 10) AS i",
    )
    .await;
    assert_eq!(pass(&world).await.bans, 0);
    // Nor can anybody make it ban.
    for wrong in ["'temporary_ban', 1, 1", "'flag', 3, NULL"] {
        let refused = world
            .client
            .batch_execute(&format!(
                "INSERT INTO antiabuse_rule_versions (rule_key, version, mode, action, severity,
                        ban_hours, window_hours, params, reason)
                 VALUES ('shared_access', 9, 'active', {wrong}, 24, '{{}}', 'x')"
            ))
            .await;
        assert!(refused.is_err(), "{wrong}");
    }

    // Both say that they live together: lower, and still visible.
    run(
        &world,
        "DELETE FROM antiabuse_findings; DELETE FROM moderation_cases;
         DELETE FROM antiabuse_access WHERE day = (now() AT TIME ZONE 'UTC')::DATE",
    )
    .await;
    let come_back = |ids: Vec<i32>| {
        let world = &world;
        async move {
            for id in ids {
                let session = platform_auth::generate_secure_id();
                sign_in(world, &world.database, id, &session, Some(HOME)).await;
            }
        }
    };
    come_back(two.to_vec()).await;
    let database = &world.database;
    database
        .declare_household(two[0], " SETTLER ")
        .await
        .unwrap();
    database.declare_household(two[1], "raider").await.unwrap();
    assert_eq!(pass(&world).await.findings, 1);
    assert_eq!(
        text(
            &world,
            "SELECT severity || ' ' || (evidence->>'declaredHousehold') || ' '
                    || (case_id IS NULL) FROM antiabuse_findings"
        )
        .await,
        "1 true true"
    );

    // Many accounts on one network: a note for each, no pairs, no cases.
    run(
        &world,
        "DELETE FROM antiabuse_findings; DELETE FROM auth_sessions;
         DELETE FROM antiabuse_access WHERE day = (now() AT TIME ZONE 'UTC')::DATE;
         INSERT INTO users (username, email, password_hash, universe_id)
         SELECT 'pupil' || i, 'pupil' || i || '@example.test', 'x', 1
         FROM generate_series(1, 30) AS i;
         INSERT INTO antiabuse_access (user_id, universe_id, day, network_digest, device_digest)
         SELECT id, 1, (now() AT TIME ZONE 'UTC')::DATE - i, decode(repeat('07', 32), 'hex'), ''
         FROM users, generate_series(1, 5) AS i WHERE username LIKE 'pupil%'",
    )
    .await;
    let everybody = world
        .client
        .query(
            "SELECT id FROM users WHERE id = ANY($1) OR username LIKE 'pupil%'",
            &[&two.to_vec()],
        )
        .await
        .unwrap();
    come_back(everybody.iter().map(|row| row.get("id")).collect()).await;
    pass(&world).await;
    assert_eq!(
        text(
            &world,
            "SELECT COUNT(*) || ' ' || MAX(severity) || ' ' || COUNT(other_id) || ' '
                    || COUNT(case_id) FROM antiabuse_findings"
        )
        .await,
        "32 1 0 0"
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM account_suspensions")
            .await,
        0
    );
}

/// ANT-019: observing writes down and does nothing, which is how permanent bans
/// start. Switching a rule on later does not punish the past.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_on_trial_only_says_what_it_would_do() {
    let world = world().await;
    set_rule(
        &world,
        "repeated_violations",
        "observe",
        "temporary_ban",
        Some(24),
    )
    .await;
    push_three_times(&world).await;
    let done = pass(&world).await;
    assert_eq!((done.bans, done.trials), (0, 1), "{done:?}");
    assert_eq!(pass(&world).await.trials, 0, "written down once");
    assert_eq!(ban_notices(&world, &world.attacker).await, 0);
    assert!(world
        .notices(&world.attacker)
        .await
        .iter()
        .all(|(kind, _)| kind != "staff_action"));

    // A signal on trial opens no case and counts for nothing.
    set_rule(&world, "pushing", "observe", "flag", None).await;
    run(
        &world,
        "ALTER TABLE fleets DISABLE TRIGGER USER; UPDATE fleets SET arrival_resolved_at = arrival_resolved_at - INTERVAL '60 days';
             ALTER TABLE fleets ENABLE TRIGGER USER;
             DELETE FROM antiabuse_findings; DELETE FROM moderation_cases",
    )
    .await;
    push_three_times(&world).await;
    pass(&world).await;
    assert_eq!(
        text(
            &world,
            "SELECT COUNT(*) || ' ' || BOOL_AND(is_trial) || ' ' || COUNT(case_id)
             FROM antiabuse_findings"
        )
        .await,
        "3 true 0"
    );
    set_rule(&world, "pushing", "active", "flag", None).await;
    set_rule(
        &world,
        "repeated_violations",
        "active",
        "temporary_ban",
        Some(24),
    )
    .await;
    assert_eq!(pass(&world).await, AntiabusePass::default());
}

/// Permanent bans: on trial unless staff switch them on, after two earlier bans
/// that were right.
#[tokio::test(flavor = "multi_thread")]
async fn a_permanent_ban_needs_a_decision_by_staff() {
    let world = world().await;
    let id = world.attacker.user_id;
    let earlier = |ended_by: &str| {
        format!(
            "ALTER TABLE fleets DISABLE TRIGGER USER; UPDATE fleets SET arrival_resolved_at = arrival_resolved_at - INTERVAL '60 days';
             ALTER TABLE fleets ENABLE TRIGGER USER;
             DELETE FROM account_suspensions; DELETE FROM antiabuse_findings;
             DELETE FROM moderation_cases;
             UPDATE users SET is_banned = FALSE, vacation_mode = FALSE, vacation_started_at = NULL;
             INSERT INTO account_suspensions (user_id, reason, suspended_at, expires_at, is_active,
                    lifted_at, ended_by, rule_key, rule_version, evidence)
             SELECT {id}, 'x', now() - i * INTERVAL '10 days', now() - i * INTERVAL '9 days', FALSE,
                    now() - i * INTERVAL '9 days', '{ended_by}', 'repeated_violations', 0, '{{}}'
             FROM generate_series(1, 2) AS i"
        )
    };
    run(&world, &earlier("time")).await;
    push_three_times(&world).await;
    let done = pass(&world).await;
    assert_eq!((done.bans, done.trials), (1, 1));
    let ban = world
        .database
        .active_ban(&id.to_string())
        .await
        .unwrap()
        .unwrap();
    assert!(ban.ends_at_unix.is_some(), "only for a time");
    assert_eq!(
        text(
            &world,
            "SELECT rule_key || ' ' || action || ' ' || (evidence->>'earlierRuleBans')
             FROM antiabuse_findings WHERE is_trial"
        )
        .await,
        "repeated_bans permanent_ban 2"
    );

    set_rule(&world, "repeated_bans", "active", "permanent_ban", None).await;
    // What staff were asked to look at again does not count either.
    let asked = "UPDATE account_suspensions SET review_asked_at = now()";
    for (ended_by, then, for_good) in [
        ("staff", "", false),
        ("time", asked, false),
        ("time", "", true),
    ] {
        run(&world, &earlier(ended_by)).await;
        run(&world, then).await;
        world
            .stock(world.attacker.planet_id, "metal = 1000000")
            .await;
        push_three_times(&world).await;
        assert_eq!(pass(&world).await.bans, 1, "{ended_by}");
        let ban = world
            .database
            .active_ban(&id.to_string())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ban.ends_at_unix.is_none(), for_good, "{ended_by}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_scan_partitions_automation_by_universe_before_looking_at_signals() {
    use game_antiabuse::{Mode, Rule, RuleKey};
    let world = default_world().await;
    let boss = staff(&world, &world.outsider, "superadmin").await;
    run(
        &world,
        &format!(
            "INSERT INTO universes (id,name,speed) VALUES(2,'Other',1);
        SET session_replication_role=replica;
        UPDATE users SET universe_id=2 WHERE id={};
        SET session_replication_role=DEFAULT;",
            world.defender.user_id
        ),
    )
    .await;
    let change_local = StaffChange::UniverseAntiabuseRule {
        universe_id: 2,
        rule: Rule {
            mode: Mode::Off,
            ..Rule::default_for(RuleKey::Automation)
        },
        reset_to: None,
    };
    change(&world, &boss, change_local).await.unwrap();
    clockwork(&world, &world.attacker).await;
    clockwork(&world, &world.defender).await;
    pass(&world).await;
    assert_eq!(
        world
            .number("SELECT user_id::bigint FROM antiabuse_findings WHERE rule_key='automation'")
            .await,
        i64::from(world.attacker.user_id)
    );
    let local = world.database.antiabuse_rules_for(Some(2)).await.unwrap();
    let version = i32::try_from(local[2]["rule"]["version"].as_i64().unwrap()).unwrap();
    change(
        &world,
        &boss,
        StaffChange::UniverseAntiabuseRule {
            universe_id: 2,
            rule: Rule {
                version,
                ..Rule::default_for(RuleKey::Automation)
            },
            reset_to: Some(0),
        },
    )
    .await
    .unwrap();
    pass(&world).await;
    assert_eq!(world.number("SELECT user_id::bigint FROM antiabuse_findings WHERE rule_key='automation' AND universe_id=2").await,i64::from(world.defender.user_id));
}

/// ANT-006: staff play too, and a person decides about them.
#[tokio::test(flavor = "multi_thread")]
async fn staff_are_never_banned_by_a_rule() {
    let world = world().await;
    staff(&world, &world.attacker, "support").await;
    push_three_times(&world).await;
    let done = pass(&world).await;
    assert_eq!((done.bans, done.trials), (0, 1), "{done:?}");
    set_rule(&world, "automation", "active", "permanent_ban", None).await;
    clockwork(&world, &world.attacker).await;
    let done = pass(&world).await;
    assert_eq!((done.findings, done.bans), (1, 0), "{done:?}");
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM account_suspensions")
            .await,
        0
    );
    assert_eq!(
        text(
            &world,
            "SELECT evidence->>'heldBack' FROM antiabuse_findings WHERE is_trial LIMIT 1"
        )
        .await,
        "staff_account"
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM moderation_cases WHERE status = 'open'")
            .await,
        1,
        "a person looks at it"
    );
}

/// A judged case counts no more, and its player starts anew.
#[tokio::test(flavor = "multi_thread")]
async fn what_staff_have_judged_does_not_count() {
    let world = world().await;
    let boss = staff(&world, &world.outsider, "superadmin").await;
    send(&world, &world.attacker, &world.defender, 100_000).await;
    send(&world, &world.attacker, &world.outsider, 100_000).await;
    pass(&world).await;
    let case_id = world.number("SELECT id FROM moderation_cases").await;
    let decision = StaffChange::DecideCase {
        case_id,
        decision: platform_db::CaseDecision::NoAction,
    };
    change(&world, &boss, decision).await.unwrap();
    send(&world, &world.attacker, &world.defender, 100_000).await;
    let done = pass(&world).await;
    assert_eq!((done.findings, done.bans), (1, 0));
    assert_eq!(
        world.number("SELECT COUNT(*) FROM moderation_cases").await,
        2
    );
}

async fn judge(
    world: &World,
    actor: &StaffActor,
    finding: i64,
    confirmed: bool,
) -> Result<Value, StaffError> {
    let judgement = StaffChange::JudgeFinding {
        finding_id: finding,
        confirmed,
        and_ban: true,
    };
    change(world, actor, judgement).await
}

/// ANT-005: gifts open a case, and count towards a ban when a person has
/// confirmed them. What was dismissed never does.
#[tokio::test(flavor = "multi_thread")]
async fn weak_evidence_bans_only_after_a_person_confirmed_it() {
    let world = default_world().await;
    severe_pushing(&world).await;
    let boss = staff(&world, &world.outsider, "superadmin").await;
    push_three_times(&world).await;
    let done = pass(&world).await;
    assert_eq!((done.findings, done.bans), (1, 0), "{done:?}");
    assert_eq!(
        text(
            &world,
            "SELECT string_agg(rule_key || ' ' || severity || ' ' || is_strong, ',')
             FROM antiabuse_findings"
        )
        .await,
        "pushing 3 false,pushing 3 false,pushing 3 false"
    );
    // The third is about gifts to the staff member.
    let findings: Vec<i64> = world
        .client
        .query(
            "SELECT id FROM antiabuse_findings ORDER BY other_id = $1, id",
            &[&world.outsider.user_id],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("id"))
        .collect();
    assert_eq!(
        judge(&world, &boss, findings[2], true).await,
        Err(StaffError::Conflict("involved"))
    );
    judge(&world, &boss, findings[0], true).await.unwrap();
    judge(&world, &boss, findings[1], true).await.unwrap();
    assert_eq!(
        judge(&world, &boss, findings[1], true).await,
        Err(StaffError::Conflict("no_change"))
    );
    assert_eq!(pass(&world).await.bans, 0, "two are confirmed");
    judge(&world, &boss, findings[1], false).await.unwrap();
    send(&world, &world.attacker, &world.defender, 100_000).await;
    // One confirmed, one dismissed, two that nobody judged.
    assert_eq!(pass(&world).await.bans, 0);
    judge(&world, &boss, findings[1], true).await.unwrap();
    assert_eq!(pass(&world).await.bans, 0, "two are confirmed");
    let last = world.number("SELECT MAX(id) FROM antiabuse_findings").await;
    judge(&world, &boss, last, true).await.unwrap();
    assert_eq!(pass(&world).await.bans, 1);
    assert_eq!(
        text(
            &world,
            "SELECT string_agg(COALESCE(found->>'verdict', 'strong'), ',')
             FROM account_suspensions, jsonb_array_elements(evidence->'findings') AS found"
        )
        .await,
        "confirmed,confirmed,confirmed"
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM staff_audit_log WHERE action = 'finding.judge' AND result = 'done'")
            .await,
        5
    );
}

/// Rows of what the scan has found, without their numbers.
async fn found(world: &World) -> String {
    text(
        world,
        "SELECT string_agg(rule_key || ' ' || user_id || ' ' || COALESCE(other_id, 0) || ' '
                || severity || ' ' || (evidence->>'sentValue') || ' ' || covers_until, ','
                ORDER BY covers_until, user_id, other_id)
         FROM antiabuse_findings",
    )
    .await
}

/// ANT-004: one gift is a note. Several to the same player are a case, with all
/// of them in it, and still no strong evidence.
#[tokio::test(flavor = "multi_thread")]
async fn notes_open_a_case_only_when_they_repeat() {
    let world = default_world().await;
    let count = "SELECT COUNT(*) || ' ' || COUNT(case_id) || ' ' || MAX(severity) || ' '
                        || BOOL_OR(is_strong) FROM antiabuse_findings";
    send(&world, &world.attacker, &world.outsider, 100_000).await;
    for _ in 0..3 {
        send(&world, &world.attacker, &world.defender, 100_000).await;
        pass(&world).await;
    }
    assert_eq!(text(&world, count).await, "4 0 2 false");
    let everywhere = platform_db::StaffScope::Everywhere;
    let page = platform_db::ReviewPage {
        limit: 50,
        ..Default::default()
    };
    let notes = |user_id| {
        let (database, everywhere, page) = (&world.database, &everywhere, &page);
        async move {
            let notes = database.antiabuse_notes(everywhere, user_id, page).await;
            notes.unwrap().len()
        }
    };
    assert_eq!(notes(None).await, 4);
    assert_eq!(notes(Some(world.attacker.user_id)).await, 4);
    assert_eq!(notes(Some(world.defender.user_id)).await, 0);
    let elsewhere = platform_db::StaffScope::Universes(vec![987]);
    let hidden = world
        .database
        .antiabuse_notes(&elsewhere, None, &page)
        .await;
    assert_eq!(hidden.unwrap().len(), 0);

    send(&world, &world.attacker, &world.defender, 100_000).await;
    assert_eq!(pass(&world).await.bans, 0);
    assert_eq!(text(&world, count).await, "5 5 3 false");
    assert_eq!(
        world.number("SELECT COUNT(*) FROM moderation_cases").await,
        1
    );
    assert_eq!(notes(None).await, 0);
}

/// Whoever stops, and wherever: the next worker finds what one that never
/// stopped would have found, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scan_in_slices_of_many_workers_finds_the_same_once() {
    use std::time::Duration;
    let world = default_world().await;
    for _ in 0..3 {
        for (from, to) in [
            (&world.attacker, &world.defender),
            (&world.defender, &world.outsider),
            (&world.attacker, &world.outsider),
        ] {
            send(&world, from, to, 100_000).await;
        }
    }
    pass(&world).await;
    let whole = found(&world).await;
    assert_eq!(whole.matches("pushing").count(), 9, "{whole}");

    // One batch at a time, each by another process, some of which are killed.
    let again = "DELETE FROM antiabuse_findings; DELETE FROM moderation_cases;
                 DELETE FROM antiabuse_scan_state";
    run(&world, again).await;
    let mut done = 0;
    let mut steps = 0;
    while done < 7 {
        steps += 1;
        assert!(steps < 400, "it goes on");
        let database = world.db.database();
        let step = tokio::spawn(async move {
            database
                .antiabuse_slice(Duration::ZERO, Duration::ZERO)
                .await
        });
        if steps % 3 == 0 {
            tokio::time::sleep(Duration::from_millis(steps % 17)).await;
            world
                .client
                .query(
                    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                     WHERE datname = current_database() AND pid <> pg_backend_pid()
                       AND backend_type = 'client backend' AND state <> 'idle'",
                    &[],
                )
                .await
                .unwrap();
        }
        // The answer may be lost although the work was committed.
        if step.await.unwrap().is_ok() {
            let caught_up = "SELECT COUNT(*) FROM antiabuse_scan_state
                             WHERE stage IS NULL AND looked_at > now() - INTERVAL '10 minutes'";
            done += 7 * world.number(caught_up).await;
        }
    }
    assert!(steps > 20, "in many steps");
    assert_eq!(found(&world).await, whole);
}

/// One account that takes too long is left out, and the others are not.
#[tokio::test(flavor = "multi_thread")]
async fn what_takes_too_long_does_not_stop_the_scan() {
    let world = default_world().await;
    send(&world, &world.attacker, &world.outsider, 100_000).await;
    send(&world, &world.defender, &world.outsider, 100_000).await;
    // A finding about this player has to wait for the row.
    let other = world.db.client().await;
    other
        .batch_execute(&format!(
            "BEGIN; SELECT 1 FROM users WHERE id = {} FOR UPDATE",
            world.attacker.user_id
        ))
        .await
        .unwrap();
    let done = pass(&world).await;
    assert_eq!((done.findings, done.left_out), (1, 1));
    assert_eq!(
        text(
            &world,
            "SELECT string_agg(user_id::TEXT, ',') FROM antiabuse_findings"
        )
        .await,
        world.defender.id
    );
}

/// Nothing is lost while no worker runs, however long that is.
#[tokio::test(flavor = "multi_thread")]
async fn a_scan_that_stood_still_for_days_catches_up() {
    let world = default_world().await;
    pass(&world).await;
    send(&world, &world.attacker, &world.defender, 100_000).await;
    time_passes(&world, 24 * 9).await;
    send(&world, &world.attacker, &world.defender, 100_000).await;
    time_passes(&world, 30).await;
    assert_eq!(pass(&world).await.findings, 2);
    assert_eq!(pass(&world).await, AntiabusePass::default());
}

/// The sums that the rules compare with are those of the game.
#[tokio::test(flavor = "multi_thread")]
async fn production_is_the_same_as_in_the_game() {
    let world = default_world().await;
    let player = &world.attacker;
    run(
        &world,
        &format!(
            "UPDATE planets SET metal_mine = 14, crystal_mine = 11, deuterium_synthesizer = 9,
                    solar_plant = 12, fusion_reactor = 3, solar_satellite = 4, metal = 2000000,
                    crystal = 0, deuterium = 50000, last_resource_update = clock_timestamp()
             WHERE user_id = {0};
             INSERT INTO gameplay_modifiers (user_id, effect, bonus_percent, source, starts_at)
             VALUES ({0}, 'metal', 25, 'test', now() - INTERVAL '1 hour'),
                    ({0}, 'energy', 10, 'test', now() - INTERVAL '1 hour'),
                    ({0}, 'crystal', 90, 'test', now() + INTERVAL '1 hour')",
            player.user_id
        ),
    )
    .await;
    let rates = world
        .database
        .gameplay_resource_projection_for_user(&player.id, &player.planet_id.to_string())
        .await
        .unwrap()
        .unwrap();
    send(&world, player, &world.defender, 1_200_000).await;
    assert_eq!(pass(&world).await.findings, 1);
    let [metal, crystal, deuterium] = [
        (game_marketplace::Resource::Metal, rates.metal_per_hour),
        (game_marketplace::Resource::Crystal, rates.crystal_per_hour),
        (
            game_marketplace::Resource::Deuterium,
            rates.deuterium_per_hour,
        ),
    ]
    .map(|(kind, rate)| rate.max(0) * 24 * kind.unit_value());
    assert!(metal > 0 && crystal > 0);
    assert_eq!(
        text(
            &world,
            "SELECT evidence->>'dailyProductionValue' FROM antiabuse_findings"
        )
        .await,
        (metal + crystal + deuterium).to_string()
    );
}

/// Nobody causes a ban by a confirmation that they could not issue.
#[tokio::test(flavor = "multi_thread")]
async fn a_ban_by_confirmation_needs_the_right_to_ban_and_a_fresh_proof() {
    let world = default_world().await;
    severe_pushing(&world).await;
    // Somebody who is not in the findings.
    run(
        &world,
        "INSERT INTO users (username, email, password_hash, universe_id)
         VALUES ('Helper', 'helper@example.test', 'x', 1), ('Chief', 'chief@example.test', 'x', 1)",
    )
    .await;
    let account = |user_id: i32| Player {
        id: user_id.to_string(),
        user_id,
        planet_id: 0,
        coordinates: (1, 1, 1),
    };
    let id = |name: &str| format!("SELECT id::BIGINT FROM users WHERE username = '{name}'");
    let helper = account(world.number(&id("Helper")).await as i32);
    let chief = account(world.number(&id("Chief")).await as i32);
    let helper = staff(&world, &helper, "super_mod").await;
    let chief = staff(&world, &chief, "superadmin").await;
    push_three_times(&world).await;
    pass(&world).await;
    let case_id = world.number("SELECT id FROM moderation_cases").await;
    let everywhere = platform_db::StaffScope::Everywhere;
    let page = || async {
        let case = world.database.antiabuse_case(&everywhere, case_id).await;
        let case = case.unwrap();
        let warns: Vec<bool> = case["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|finding| finding["confirmingBans"].as_bool().unwrap())
            .collect();
        (warns, case["banWaiting"].as_bool().unwrap())
    };
    let first = world.number("SELECT MIN(id) FROM antiabuse_findings").await;
    let release = StaffChange::ReleaseRuleBan { case_id };
    assert_eq!(page().await, (vec![false; 3], false));
    let answer = judge(&world, &helper, first, true).await.unwrap();
    assert_eq!(answer["ban"], "none");
    judge(&world, &helper, first + 1, true).await.unwrap();
    assert_eq!(
        page().await,
        (vec![false, false, true], false),
        "it says so"
    );
    assert_eq!(
        change(&world, &chief, release.clone()).await,
        Err(StaffError::Conflict("no_ban_waiting"))
    );

    // Stored, and nothing happens.
    let answer = judge(&world, &helper, first + 2, true).await.unwrap();
    assert_eq!(
        (&answer["verdict"], &answer["ban"]),
        (&json!("confirmed"), &json!("waits"))
    );
    assert_eq!(pass(&world).await.bans, 0);
    assert_eq!(page().await, (vec![false; 3], true));
    let list = platform_db::ReviewPage {
        limit: 50,
        ..Default::default()
    };
    let cases = world.database.antiabuse_cases(&everywhere, &list).await;
    assert_eq!(cases.unwrap()[0]["banWaiting"], true);
    assert_eq!(
        change(&world, &helper, release.clone()).await,
        Err(StaffError::PermissionDenied)
    );

    // The right alone is not enough: not without a fresh proof, nor by accident.
    let age = |minutes: i32| {
        format!(
            "UPDATE auth_sessions SET second_factor_at = now() - INTERVAL '{minutes} minutes'
             WHERE user_id = {}",
            chief.user_id().unwrap()
        )
    };
    run(&world, &age(60)).await;
    assert_eq!(
        change(&world, &chief, release.clone()).await,
        Err(StaffError::StepUpRequired)
    );
    judge(&world, &chief, first + 2, false).await.unwrap();
    let answer = judge(&world, &chief, first + 2, true).await.unwrap();
    assert_eq!(answer["ban"], "waits");
    run(&world, &age(0)).await;
    judge(&world, &chief, first + 2, false).await.unwrap();
    let unaware = StaffChange::JudgeFinding {
        finding_id: first + 2,
        confirmed: true,
        and_ban: false,
    };
    assert_eq!(
        change(&world, &chief, unaware).await.unwrap()["ban"],
        "waits"
    );
    assert_eq!(pass(&world).await.bans, 0);

    let answer = change(&world, &chief, release).await.unwrap();
    assert_eq!(answer["ban"], "follows");
    assert_eq!(pass(&world).await.bans, 1);

    // Whoever let it happen does not decide about the appeal.
    let accused = world.attacker.user_id;
    let ban = world.database.active_ban(&accused.to_string()).await;
    let ban_id = ban.unwrap().unwrap().ban_id;
    let text = "It was a present";
    world
        .database
        .file_ban_appeal(accused, ban_id, text)
        .await
        .unwrap();
    let accept = StaffChange::DecideAppeal {
        appeal_id: world.number("SELECT id FROM ban_appeals").await,
        accept: true,
    };
    assert_eq!(
        change(&world, &chief, accept).await,
        Err(StaffError::Conflict("own_ban"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dismissed_findings_never_count_not_even_strong_ones() {
    let world = world().await;
    let boss = staff(&world, &world.outsider, "superadmin").await;
    clockwork(&world, &world.attacker).await;
    pass(&world).await;
    let finding = world.number("SELECT id FROM antiabuse_findings").await;
    judge(&world, &boss, finding, false).await.unwrap();
    // Not even if the rule bans by itself.
    set_rule(&world, "automation", "active", "permanent_ban", None).await;
    run(
        &world,
        "UPDATE antiabuse_findings SET action = 'permanent_ban'",
    )
    .await;
    assert_eq!(pass(&world).await.bans, 0);
    let case_id = world.number("SELECT id FROM moderation_cases").await;
    let decision = StaffChange::DecideCase {
        case_id,
        decision: platform_db::CaseDecision::NoAction,
    };
    change(&world, &boss, decision).await.unwrap();
    assert_eq!(
        judge(&world, &boss, finding, true).await,
        Err(StaffError::Conflict("case_closed"))
    );
}

/// The way around the pushing rule: into the treasury, and out by somebody else.
#[tokio::test(flavor = "multi_thread")]
async fn resources_passed_on_by_a_treasury_are_flagged_and_never_ban() {
    use game_alliance::AllianceRank;
    use platform_db::{AllianceFoundInput, CargoShips, TreasuryMove};
    let world = default_world().await;
    let database = &world.database;
    let (giver, taker) = (&world.attacker, &world.defender);
    let alliance = database
        .found_alliance(
            giver.user_id,
            &AllianceFoundInput {
                name: "Two of a kind".to_string(),
                tag: "TWO".to_string(),
                description: String::new(),
                planet_id: giver.planet_id,
            },
        )
        .await
        .unwrap();
    let application = database
        .apply_to_alliance(taker.user_id, alliance, "Hello")
        .await
        .unwrap();
    database
        .answer_alliance_application(giver.user_id, application, true)
        .await
        .unwrap();
    database
        .change_alliance_rank(giver.user_id, taker.user_id, AllianceRank::Leader)
        .await
        .unwrap();
    run(&world, "UPDATE planets SET large_cargo = 1000").await;
    let carry = |player: &Player, direction, metal| {
        let input = platform_db::TreasuryMoveInput {
            command_id: platform_auth::generate_secure_id()[..20].to_string(),
            planet_id: player.planet_id,
            metal,
            crystal: 0,
            deuterium: 0,
            ships: CargoShips {
                small_cargo: 0,
                large_cargo: 50,
            },
        };
        let (world, user_id) = (&world, player.user_id);
        async move {
            world
                .database
                .move_alliance_treasury(user_id, direction, &input)
                .await
                .unwrap();
            world.make_due().await;
            world.tick().await;
        }
    };
    carry(giver, TreasuryMove::Deposit, 300_000).await;
    assert_eq!(
        pass(&world).await,
        AntiabusePass::default(),
        "a deposit is no breach"
    );
    carry(giver, TreasuryMove::Withdrawal, 100_000).await;
    assert_eq!(
        pass(&world).await,
        AntiabusePass::default(),
        "nor is taking back what is one's own"
    );
    carry(taker, TreasuryMove::Withdrawal, 200_000).await;
    let done = pass(&world).await;
    assert_eq!((done.findings, done.bans), (1, 0), "{done:?}");
    assert_eq!(
        text(
            &world,
            "SELECT rule_key || ' ' || user_id || ' ' || other_id || ' ' || severity || ' '
                    || action || ' ' || (evidence->>'sentValue') || ' '
                    || (evidence->>'withdrawals') || ' ' || (case_id IS NOT NULL)
             FROM antiabuse_findings"
        )
        .await,
        format!(
            "alliance_treasury {} {} 2 flag {} 1 false",
            taker.user_id,
            giver.user_id,
            200_000 * game_marketplace::Resource::Metal.unit_value()
        )
    );
    assert_eq!(pass(&world).await, AntiabusePass::default(), "once");
    // Nobody can make it ban or count by itself.
    for wrong in ["'temporary_ban', 1, FALSE", "'flag', NULL, TRUE"] {
        let refused = world
            .client
            .batch_execute(&format!(
                "INSERT INTO antiabuse_rule_versions (rule_key, version, mode, severity,
                        window_hours, params, reason, action, ban_hours, strong_evidence)
                 VALUES ('alliance_treasury', 9, 'active', 3, 24, '{{}}', 'x', {wrong})"
            ))
            .await;
        assert!(refused.is_err(), "{wrong}");
    }
}

/// Equal orders that wait in a shipyard start one after the other like a clock.
/// Only when the player gave them says anything about the player.
#[tokio::test(flavor = "multi_thread")]
async fn orders_that_start_by_themselves_are_not_automation() {
    let world = default_world().await;
    run(
        &world,
        &format!(
            "INSERT INTO shipyard_queue (planet_id, unit_type, quantity, start_time, end_time,
                    metal_cost, crystal_cost, deuterium_cost, status, ordered_at)
             SELECT {}, 'light_fighter', 1, now() - i * INTERVAL '20 minutes',
                    now() - (i - 1) * INTERVAL '20 minutes', 0, 0, 0, 'completed',
                    now() - INTERVAL '3 days' + i * INTERVAL '7 seconds'
             FROM generate_series(1, 330) AS i",
            world.attacker.planet_id
        ),
    )
    .await;
    assert_eq!(pass(&world).await, AntiabusePass::default());
    // The same rhythm, but of orders.
    run(
        &world,
        "UPDATE shipyard_queue SET ordered_at = start_time AT TIME ZONE current_setting('TimeZone')
                + INTERVAL '19 minutes'",
    )
    .await;
    assert_eq!(pass(&world).await.findings, 1);
    assert_eq!(
        text(
            &world,
            "SELECT rule_key || ' ' || is_strong FROM antiabuse_findings"
        )
        .await,
        "automation true"
    );
}

/// ANT-009 to ANT-012.
#[tokio::test(flavor = "multi_thread")]
async fn an_appeal_is_decided_by_somebody_else_and_restores_everything() {
    let world = world().await;
    let id = world.attacker.user_id;
    let boss = staff(&world, &world.outsider, "superadmin").await;
    let database = &world.database;
    push_three_times(&world).await;
    pass(&world).await;
    let ban_id = database
        .active_ban(&id.to_string())
        .await
        .unwrap()
        .unwrap()
        .ban_id;

    let other = world.defender.user_id;
    assert_eq!(
        database.file_ban_appeal(other, ban_id, "Not mine").await,
        Err(StaffError::NotFound)
    );
    for wrong in ["  ", &"x".repeat(2_001)] {
        assert_eq!(
            database.file_ban_appeal(id, ban_id, wrong).await,
            Err(StaffError::Invalid("text"))
        );
    }
    database
        .file_ban_appeal(id, ban_id, "It was a present")
        .await
        .unwrap();
    assert_eq!(
        database.file_ban_appeal(id, ban_id, "Again").await,
        Err(StaffError::Conflict("already_appealed"))
    );
    let appeal_id = world.number("SELECT id FROM ban_appeals").await;
    let accept = StaffChange::DecideAppeal {
        appeal_id,
        accept: true,
    };
    change(&world, &boss, accept.clone()).await.unwrap();
    assert_eq!(
        change(&world, &boss, accept).await,
        Err(StaffError::Conflict("appeal_decided"))
    );
    assert_eq!(database.active_ban(&id.to_string()).await.unwrap(), None);
    assert_eq!(
        text(
            &world,
            "SELECT ended_by || '/' || lift_reason || '/' || (SELECT is_banned FROM users
                 WHERE id = user_id) FROM account_suspensions"
        )
        .await,
        "staff/We looked at it again/false"
    );
    assert!(world
        .notices(&world.attacker)
        .await
        .iter()
        .any(|(_, facts)| facts["event"] == "appeal_accepted"
            && facts["facts"]["reason"] == "We looked at it again"));
    assert_eq!(pass(&world).await.bans, 0, "the evidence was judged");

    // A ban by a person: not decided by the same one. Rejected, it stays.
    let ban = StaffChange::Ban {
        user_id: id,
        ends_at_unix: None,
        case_id: None,
    };
    change(&world, &boss, ban).await.unwrap();
    let ban_id = database
        .active_ban(&id.to_string())
        .await
        .unwrap()
        .unwrap()
        .ban_id;
    database.file_ban_appeal(id, ban_id, "Why?").await.unwrap();
    let appeal_id = world.number("SELECT MAX(id) FROM ban_appeals").await;
    let reject = StaffChange::DecideAppeal {
        appeal_id,
        accept: false,
    };
    assert_eq!(
        change(&world, &boss, reject.clone()).await,
        Err(StaffError::Conflict("own_ban"))
    );
    let second = staff(&world, &world.defender, "superadmin").await;
    change(&world, &second, reject).await.unwrap();
    assert!(database
        .active_ban(&id.to_string())
        .await
        .unwrap()
        .is_some());
    let appeal = database.ban_appeal(id, ban_id).await.unwrap().unwrap();
    assert_eq!(appeal.status, "rejected");
    assert_eq!(
        appeal.decision_reason.as_deref(),
        Some("We looked at it again")
    );
}

/// Real trades on the market, always to the loss of the same side.
#[tokio::test(flavor = "multi_thread")]
async fn one_sided_trades_are_found_and_fair_ones_are_not() {
    let world = world().await;
    let (loser, winner) = (&world.attacker, &world.defender);
    let trade = |given: i64, received: i64| {
        format!(
            "INSERT INTO market_listings (universe_id, seller_id, planet_id, command_id,
                    offered_resource, offered_amount, wanted_resource, wanted_amount, fee_amount,
                    fuel_reserved, small_cargo, large_cargo, status, created_at, expires_at,
                    ended_at, buyer_id, accepted_at, price_milli)
             SELECT 1, {}, {}, 'c' || i || random(), 'metal', {given}, 'crystal', {received}, 0, 1,
                    1, 0, 'completed', now(), now() + INTERVAL '1 day', now(), {}, now(), 1000
             FROM generate_series(1, 3) AS i",
            loser.user_id, loser.planet_id, winner.user_id
        )
    };
    // 3 metal are worth 2 crystal.
    run(&world, &trade(30_000, 20_000)).await;
    assert_eq!(pass(&world).await, AntiabusePass::default());
    run(&world, "DELETE FROM market_listings").await;
    run(&world, &trade(30_000, 10_000)).await;
    assert_eq!(pass(&world).await.findings, 1);
    assert_eq!(
        text(
            &world,
            "SELECT user_id || ' ' || other_id || ' ' || (evidence->>'lossPercent')
             FROM antiabuse_findings"
        )
        .await,
        format!("{} {} 50", loser.user_id, winner.user_id)
    );
}

/// Orders like clockwork. The game's own bots and restricted players are not
/// looked at.
#[tokio::test(flavor = "multi_thread")]
async fn clockwork_is_found_and_bots_are_left_alone() {
    let world = world().await;
    let orders = |player: &Player, step: &str| {
        format!(
            "INSERT INTO research_queue (user_id, planet_id, research_type, level, start_time,
                    end_time, metal_cost, crystal_cost, deuterium_cost, status)
             SELECT {}, {}, 'energy_technology', 1, at, at + INTERVAL '1 second', 0, 0, 0,
                    'completed'
             FROM (SELECT (now() AT TIME ZONE 'UTC') - {step} AS at
                   FROM generate_series(1, 300) AS i) AS moment",
            player.user_id, player.planet_id
        )
    };
    run(
        &world,
        &orders(&world.attacker, "i * INTERVAL '10 minutes'"),
    )
    .await;
    run(
        &world,
        &orders(&world.defender, "i * INTERVAL '10 minutes'"),
    )
    .await;
    run(
        &world,
        &orders(
            &world.outsider,
            "(i * 15 + i * i % 11 + i / 50 * 480) * INTERVAL '1 minute'",
        ),
    )
    .await;
    run(
        &world,
        &format!(
            "UPDATE users SET privacy_restriction_active = TRUE WHERE id = {}",
            world.defender.user_id
        ),
    )
    .await;
    assert_eq!(pass(&world).await.findings, 1);
    assert_eq!(
        text(&world, "SELECT user_id FROM antiabuse_findings").await,
        world.attacker.id
    );
    run(
        &world,
        &format!(
            "DELETE FROM antiabuse_findings;
             INSERT INTO bot_profiles (user_id, personality_type) VALUES ({}, 'resource_hoarder')",
            world.attacker.user_id
        ),
    )
    .await;
    assert_eq!(pass(&world).await, AntiabusePass::default());
}

/// Orders at moments that `at` says for each `i`, in seconds before now.
async fn orders_at(world: &World, player: &Player, count: i32, at: &str) {
    run(
        world,
        &format!(
            "INSERT INTO research_queue (user_id, planet_id, research_type, level, start_time,
                    end_time, metal_cost, crystal_cost, deuterium_cost, status)
             SELECT {}, {}, 'energy_technology', 1, at, at + INTERVAL '1 second', 0, 0, 0,
                    'completed'
             FROM (SELECT date_trunc('second', now() AT TIME ZONE 'UTC')
                          - ({at}) * INTERVAL '1 second' AS at
                   FROM generate_series(1, {count}) AS i) AS moment",
            player.user_id, player.planet_id
        ),
    )
    .await;
}

/// All that was ordered and found happened four and a half days earlier.
async fn days_pass(world: &World) {
    time_passes(world, 108).await;
    run(
        world,
        "UPDATE research_queue SET start_time = start_time - INTERVAL '108 hours',
                end_time = end_time - INTERVAL '108 hours';
         UPDATE antiabuse_findings SET found_at = found_at - INTERVAL '108 hours';
         UPDATE mcp_calls SET occurred_at = occurred_at - INTERVAL '108 hours'",
    )
    .await;
}

/// ANT-005: nobody is banned for relaunching when the countdown ends, not even
/// day and night, nor for what an agent did that the policy for MCP allows. A
/// program that never sleeps and never misses a second is, and staff read why.
#[tokio::test(flavor = "multi_thread")]
async fn a_quick_reaction_is_no_program_and_a_program_is_banned_with_the_reason() {
    let world = default_world().await;
    let (person, bot, with_agent) = (&world.attacker, &world.defender, &world.outsider);
    let mut bans = 0;
    for _ in 0..3 {
        days_pass(&world).await;
        // Ten minutes, and a different number of seconds until the button is pressed.
        orders_at(&world, person, 640, "i * 604 + i * i % 8").await;
        for player in [bot, with_agent] {
            orders_at(&world, player, 640, "i * 605 + i % 2").await;
        }
        run(
            &world,
            &format!(
                "INSERT INTO mcp_calls (occurred_at, server, universe_id, user_id, tool, arguments,
                        decision, reason, result, duration_ms)
                 SELECT start_time AT TIME ZONE 'UTC' - INTERVAL '300 milliseconds', 'player',
                        universe_id, user_id, 'start_research', '{{}}', 'allow', 'rule', 'done', 400
                 FROM research_queue JOIN users ON users.id = user_id
                 WHERE user_id = {} AND start_time > (now() AT TIME ZONE 'UTC') - INTERVAL '108 hours'",
                with_agent.user_id
            ),
        )
        .await;
        bans += pass(&world).await.bans;
    }
    assert_eq!(bans, 1);
    assert_eq!(
        text(
            &world,
            "SELECT string_agg(concat_ws(' ', user_id, level, is_strong, times), ',' ORDER BY user_id, level)
             FROM (SELECT user_id, evidence->>'level' AS level, is_strong, COUNT(*) AS times
                   FROM antiabuse_findings WHERE rule_key = 'automation' GROUP BY 1, 2, 3) AS found"
        )
        .await,
        format!(
            "{0} case f 3,{1} beyond_a_person t 3,{1} case f 3",
            person.id, bot.id
        ),
        "a program is first a case, after two days"
    );
    let hidden = "SELECT string_agg(DISTINCT severity::TEXT, ',') FROM antiabuse_findings
                  WHERE rule_key <> 'automation'";
    assert_eq!(text(&world, hidden).await, "1", "the other rule only notes");
    let banned = text(
        &world,
        "SELECT string_agg(user_id::TEXT, ',') FROM account_suspensions",
    );
    assert_eq!(banned.await, bot.id);
    let words = text(
        &world,
        "SELECT evidence->'findings'->2->'evidence'->>'explanation' FROM account_suspensions",
    )
    .await;
    assert!(
        words.contains("day or night") && words.contains("A person could not have done this"),
        "{words}"
    );
}

/// ANT-005: gifts, loans, trades and treasuries never ban before a person has
/// confirmed them: not by a new setting on any way, and not by one that was
/// stored before, together with findings and bans of an older program.
#[tokio::test(flavor = "multi_thread")]
async fn what_players_give_each_other_never_bans_without_a_person() {
    use game_antiabuse::{Rule, RuleAction, RuleKey};
    const KEYS: [&str; 7] = [
        "pushing",
        "one_sided_trade",
        "alliance_treasury",
        "arranged_battles",
        "joint_attacks",
        "detours",
        "hidden_automation",
    ];
    let world = default_world().await;
    let step = include_str!("../../../database/sql/steps/274_automatic_bans_to_review.sql");
    let boss = staff(&world, &world.outsider, "superadmin").await;
    let assistant = StaffActor::mcp(world.outsider.user_id, 1, None);
    let insert = |key: &str, wrong: &str| {
        format!(
            "INSERT INTO antiabuse_rule_versions (rule_key, version, mode, severity, window_hours,
                    params, reason, action, ban_hours, strong_evidence)
             VALUES ('{key}', 1, 'active', 3, 24, '{}', 'x', {wrong})",
            json!(Rule::default_for(RuleKey::parse(key).unwrap()).params)
        )
    };
    for key in KEYS {
        let rule = Rule::default_for(RuleKey::parse(key).unwrap());
        for wrong in [
            Rule {
                strong_evidence: true,
                ..rule.clone()
            },
            Rule {
                action: RuleAction::TemporaryBan,
                ban_hours: Some(24),
                ..rule.clone()
            },
            Rule {
                action: RuleAction::PermanentBan,
                ..rule.clone()
            },
        ] {
            let wrong = StaffChange::SetAntiabuseRule { rule: wrong };
            assert_eq!(
                change(&world, &boss, wrong.clone()).await,
                Err(StaffError::Invalid("needs_confirmation")),
                "{key}"
            );
            // An assistant has no session, and without one nothing changes.
            assert_eq!(
                change(&world, &assistant, wrong).await,
                Err(StaffError::SessionRequired),
                "{key}"
            );
        }
        for wrong in [
            "'temporary_ban', 24, FALSE",
            "'permanent_ban', NULL, FALSE",
            "'flag', NULL, TRUE",
        ] {
            let refused = world.client.batch_execute(&insert(key, wrong)).await;
            let refused = refused.expect_err(wrong);
            let refused = refused.as_db_error().unwrap();
            assert!(
                refused.message().starts_with("needs_confirmation: "),
                "{refused:?}"
            );
        }
    }

    // As an older program has left it.
    run(
        &world,
        "ALTER TABLE antiabuse_rule_versions DISABLE TRIGGER antiabuse_rules_need_confirmation;
         ALTER TABLE antiabuse_findings DROP CONSTRAINT antiabuse_findings_strong_check;",
    )
    .await;
    run(&world, &insert("pushing", "'temporary_ban', 24, TRUE")).await;
    run(
        &world,
        &insert("one_sided_trade", "'permanent_ban', NULL, FALSE"),
    )
    .await;
    for (player, verdict) in [
        (&world.attacker, "NULL, NULL, NULL"),
        (&world.defender, "'confirmed', 'x', now()"),
    ] {
        run(
            &world,
            &format!(
                "WITH item AS (
                    INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
                    SELECT universe_id, 'anticheat', nextval('antiabuse_case_numbers'), id
                    FROM users WHERE id = {0} RETURNING id, universe_id)
                 INSERT INTO antiabuse_findings (universe_id, user_id, other_id, rule_key,
                        rule_version, severity, action, is_trial, evidence, covers_until, case_id,
                        is_strong, verdict, verdict_reason, judged_at)
                 SELECT universe_id, {0}, {1}, rule.key, 1, 3, rule.action, FALSE, '{{}}',
                        now() - i * INTERVAL '1 day', id, TRUE, {verdict}
                 FROM item, generate_series(1, 3) AS i,
                      (VALUES ('pushing', 'temporary_ban'), ('one_sided_trade', 'permanent_ban'))
                          AS rule (key, action)",
                player.user_id, world.outsider.user_id
            ),
        )
        .await;
    }
    assert_eq!(pass(&world).await.bans, 0, "the settings do not count");
    let shown = world
        .database
        .antiabuse_rule_history(RuleKey::Pushing)
        .await;
    assert_eq!(shown.unwrap()[0]["rule"]["strongEvidence"], true);

    for player in [&world.attacker, &world.defender] {
        let evidence: Value = world
            .client
            .query_one(
                "SELECT jsonb_build_object('findings', jsonb_agg(jsonb_build_object(
                    'id', id, 'ruleKey', rule_key, 'isStrong', TRUE, 'verdict', verdict)))
                 FROM antiabuse_findings WHERE user_id = $1",
                &[&player.user_id],
            )
            .await
            .unwrap()
            .get(0);
        let ban = platform_db::RuleBan {
            user_id: player.user_id,
            rule_key: "repeated_violations",
            rule_version: 0,
            reason: "Automatic check",
            evidence,
            ends_at_unix: Some(2_000_000_000),
        };
        world.database.ban_for_rule(&ban).await.unwrap();
    }
    for _ in 0..2 {
        run(&world, step).await;
    }
    assert_eq!(
        text(
            &world,
            "SELECT string_agg(concat_ws(' ', rule_key, version, mode, action, ban_hours,
                    strong_evidence), ',' ORDER BY rule_key, version)
             FROM antiabuse_rule_versions"
        )
        .await,
        "one_sided_trade 1 active permanent_ban f,one_sided_trade 2 active flag f,\
         pushing 1 active temporary_ban 24 t,pushing 2 active flag f"
    );
    let count = "SELECT COUNT(*) FROM antiabuse_findings WHERE is_strong";
    assert_eq!(world.number(count).await, 0);
    let asked = "SELECT user_id FROM account_suspensions WHERE review_asked_at IS NOT NULL";
    assert_eq!(
        text(&world, asked).await,
        world.attacker.user_id.to_string(),
        "only the ban that nobody had confirmed"
    );
    let strong = insert("pushing", "'flag', NULL, TRUE");
    assert!(
        world.client.batch_execute(&strong).await.is_err(),
        "closed again"
    );
    assert_eq!(pass(&world).await.bans, 0);
}

/// Bans by the old measure: a program of before that still runs cannot add one,
/// and those there are go to staff, once, and do not count until staff say so.
#[tokio::test(flavor = "multi_thread")]
async fn bans_for_quick_reactions_go_before_staff() {
    let world = default_world().await;
    let step = include_str!("../../../database/sql/steps/274_automatic_bans_to_review.sql");
    let (player, lifted) = (&world.attacker, &world.defender);
    let old_findings = |player: &Player| {
        format!(
            "WITH item AS (
                INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
                SELECT universe_id, 'anticheat', nextval('antiabuse_case_numbers'), id
                FROM users WHERE id = {0} RETURNING id, universe_id)
             INSERT INTO antiabuse_findings (universe_id, user_id, rule_key, rule_version, severity,
                    action, is_trial, evidence, covers_until, case_id, is_strong)
             SELECT universe_id, {0}, 'automation', 0, 3, 'flag', FALSE,
                    '{{\"regular\": true, \"noRest\": false}}', now() - i * INTERVAL '1 day', id, TRUE
             FROM item, generate_series(1, 3) AS i",
            player.user_id
        )
    };
    for player in [player, lifted] {
        run(&world, &old_findings(player)).await;
    }
    assert_eq!(pass(&world).await.bans, 0, "no ban by the old measure");

    // What the old program did.
    for player in [player, lifted] {
        let evidence: Value = world
            .client
            .query_one(
                "SELECT jsonb_build_object('caseId', MAX(case_id), 'findings', jsonb_agg(
                    jsonb_build_object('id', id, 'ruleKey', rule_key, 'isStrong', TRUE,
                                       'verdict', verdict)))
                 FROM antiabuse_findings WHERE user_id = $1",
                &[&player.user_id],
            )
            .await
            .unwrap()
            .get(0);
        world
            .database
            .ban_for_rule(&platform_db::RuleBan {
                user_id: player.user_id,
                rule_key: "repeated_violations",
                rule_version: 0,
                reason: "Automatic check",
                evidence,
                ends_at_unix: Some(4_000_000_000 / 2),
            })
            .await
            .unwrap();
    }
    run(
        &world,
        &format!(
            "UPDATE moderation_cases SET status = 'closed', closed_at = now(), decided_at = now(),
                    decision = 'banned', decision_reason = 'The rule says so';
             UPDATE account_suspensions SET is_active = FALSE, lifted_at = now(),
                    ended_by = 'staff' WHERE user_id = {}",
            lifted.user_id
        ),
    )
    .await;
    for _ in 0..2 {
        run(&world, step).await;
    }
    assert_eq!(
        text(
            &world,
            "SELECT string_agg(concat_ws(' ', accused_id, ban.is_active, ban.review_asked_at IS NULL,
                    (SELECT COUNT(*) FROM antiabuse_findings AS finding
                     WHERE case_id = item.id AND NOT is_strong),
                    (SELECT COUNT(*) FROM moderation_case_notes WHERE case_id = item.id)), ',')
             FROM moderation_cases AS item JOIN account_suspensions AS ban ON ban.case_id = item.id
             WHERE item.status = 'open'"
        )
        .await,
        format!("{} t f 3 1", player.user_id)
    );
    let notified = "SELECT COUNT(*) FROM admin_notifications
                    WHERE notification_type = 'automatic_ban_to_review'";
    assert_eq!(world.number(notified).await, 1);
    let page = platform_db::ReviewPage {
        status: Some("open".into()),
        limit: 50,
        ..Default::default()
    };
    let everywhere = platform_db::StaffScope::Everywhere;
    let cases = world.database.antiabuse_cases(&everywhere, &page).await;
    let cases = cases.unwrap();
    assert_eq!(cases.len(), 1);
    assert_eq!(
        (
            &cases[0]["reviewsBan"],
            &cases[0]["isBanned"],
            &cases[0]["banWaiting"]
        ),
        (&json!(true), &json!(true), &json!(false))
    );

    // Staff say that it was right.
    let boss = staff(&world, &world.outsider, "superadmin").await;
    let decision = StaffChange::DecideCase {
        case_id: cases[0]["id"].as_i64().unwrap(),
        decision: platform_db::CaseDecision::Banned,
    };
    change(&world, &boss, decision).await.unwrap();
}

/// ANT-011 for others: nothing a player gets differs because of a finding about
/// somebody else.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_hears_that_somebody_else_was_flagged() {
    let world = world().await;
    push_three_times(&world).await;
    let cursor = world.database.live_cursor().await.unwrap();
    let before = world.notices(&world.defender).await;
    pass(&world).await;
    assert_eq!(world.notices(&world.defender).await, before);
    let (events, _) = world.database.read_live_events(&cursor).await.unwrap();
    for event in events {
        match event.audience {
            LiveAudience::Player { user_id, .. } => {
                assert_eq!(
                    user_id.to_string(),
                    world.attacker.id,
                    "{}",
                    event.event_type
                )
            }
            other => panic!("{other:?}: {}", event.event_type),
        }
    }
    // The same answer for a name that is flagged, unknown, or has said the same.
    let id = world.defender.user_id;
    for name in ["raider", "nobody-has-this", "bystander"] {
        assert_eq!(world.database.declare_household(id, name).await, Ok(()));
    }
    assert_eq!(world.database.household(id).await.unwrap().len(), 3);
}

/// Time limits, and erasure of either side.
#[tokio::test(flavor = "multi_thread")]
async fn old_and_erased_data_goes() {
    let world = world().await;
    let id = world.attacker.user_id;
    for player in [&world.attacker, &world.defender] {
        let session = platform_auth::generate_secure_id();
        sign_in(
            &world,
            &world.database,
            player.user_id,
            &session,
            Some(HOME),
        )
        .await;
    }
    push_three_times(&world).await;
    pass(&world).await;
    let ban_id = world
        .database
        .active_ban(&id.to_string())
        .await
        .unwrap()
        .unwrap()
        .ban_id;
    world
        .database
        .file_ban_appeal(id, ban_id, "I am Raider")
        .await
        .unwrap();
    assert_eq!(
        world.number("SELECT COUNT(*) FROM antiabuse_access").await,
        2
    );
    run(
        &world,
        "UPDATE antiabuse_access SET day = day - 31;
         UPDATE antiabuse_findings SET found_at = found_at - INTERVAL '200 days'",
    )
    .await;
    assert_eq!(world.database.forget_old_antiabuse_data().await.unwrap(), 2);
    assert_eq!(
        world.number("SELECT COUNT(*) FROM antiabuse_access").await,
        0
    );
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM antiabuse_findings")
            .await,
        3,
        "the case is open"
    );
    run(
        &world,
        &format!(
            "ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent;
             ALTER TABLE users DISABLE TRIGGER USER;
             ALTER TABLE users ENABLE TRIGGER users_erase_antiabuse;
             UPDATE users SET privacy_erased_at = now() WHERE id = {id}"
        ),
    )
    .await;
    assert_eq!(
        text(
            &world,
            "SELECT (SELECT COUNT(*) FROM antiabuse_findings) || ' '
                 || (SELECT status FROM moderation_cases) || ' '
                 || (SELECT COUNT(appeal_text) FROM ban_appeals)"
        )
        .await,
        "0 closed 0"
    );
}

/// A merge of universes takes all of it along.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_takes_findings_cases_and_appeals_along() {
    let world = world().await;
    let admin = UniverseActor {
        user_id: world.outsider.user_id,
        universe_id: Some(1),
    };
    let database = &world.database;
    let target = database
        .create_universe(
            platform_db::UniverseCreateInput {
                name: "Target".to_string(),
                speed: 1,
                registration_open: true,
                seed: Some(1),
            },
            admin,
        )
        .await
        .unwrap()
        .id;
    let id = world.attacker.user_id;
    for player in [&world.attacker, &world.defender] {
        let session = platform_auth::generate_secure_id();
        sign_in(&world, database, player.user_id, &session, Some(HOME)).await;
    }
    push_three_times(&world).await;
    pass(&world).await;
    database.declare_household(id, "settler").await.unwrap();
    let ban_id = database
        .active_ban(&id.to_string())
        .await
        .unwrap()
        .unwrap()
        .ban_id;
    database
        .file_ban_appeal(id, ban_id, "Please")
        .await
        .unwrap();
    world.make_due().await;
    world.tick().await;
    for (universe, states) in [
        (1, &[game_universe::UniverseState::Maintenance][..]),
        (
            target,
            &[
                game_universe::UniverseState::Online,
                game_universe::UniverseState::Maintenance,
            ][..],
        ),
    ] {
        for next in states {
            let change = UniverseChange::State {
                next: *next,
                notice: Default::default(),
            };
            database
                .change_universe(universe, change, admin)
                .await
                .unwrap();
        }
    }
    let plan = database.plan_universe_merge(1, target).await.unwrap();
    database
        .merge_universes(1, target, &plan.digest, admin)
        .await
        .unwrap();
    for (table, rows) in [
        ("antiabuse_access", 2),
        ("antiabuse_findings", 3),
        ("household_declarations", 1),
        ("ban_appeals", 1),
        ("moderation_cases", 1),
    ] {
        assert_eq!(
            text(
                &world,
                &format!("SELECT COUNT(*) || ' ' || MIN(universe_id) FROM {table}")
            )
            .await,
            format!("{rows} {target}"),
            "{table}"
        );
    }
    assert_eq!(pass(&world).await, AntiabusePass::default());
}
