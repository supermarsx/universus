//! How long the anti-cheat scan of a whole shard takes, and how late fleets are
//! meanwhile. A small shard for a short time unless `ANTIABUSE_SCALE_PLAYERS` and
//! `ANTIABUSE_SCALE_SECONDS` say otherwise; `--nocapture` prints the times.

#[path = "../../platform-db/tests/fleet_support/mod.rs"]
mod fleet_support;

use std::collections::BTreeMap;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use fleet_support::World;

async fn run(world: &World, what: &str, sql: &str) {
    let start = Instant::now();
    world
        .client
        .batch_execute(sql)
        .await
        .unwrap_or_else(|error| panic!("{what}: {error:?}"));
    println!("  {what}: {:.1} s", start.elapsed().as_secs_f64());
}

fn setting(name: &str, default: i32) -> i32 {
    std::env::var(name).map_or(default, |value| {
        value
            .parse()
            .unwrap_or_else(|_| panic!("{name} is a number"))
    })
}

/// The real program, killed when the test ends however it ends.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Fleets that come due one after the other while the program runs, and how
/// late they arrived.
async fn lateness(
    world: &World,
    seconds: i32,
    (rate, fleet_interval): (i32, i32),
    scan: Option<&str>,
    crowded: bool,
) -> f64 {
    // `rate` a second, from three seconds after the start.
    let first: i32 = world
        .client
        .query_one("SELECT MAX(id) + 1 FROM fleets", &[])
        .await
        .unwrap()
        .get(0);
    // In a crowd ten players send to each other, so arrivals want the same
    // players and planets, in every order.
    let (sender, receiver) = if crowded {
        ("1 + i % 10", "1 + (i % 10 + 1 + i % 7) % 10")
    } else {
        (
            "1 + (i * 13) % (SELECT COUNT(*) FROM crowd)",
            "1 + crowd.n % (SELECT COUNT(*) FROM crowd)",
        )
    };
    run(
        world,
        "fleets under way",
        &format!(
            "ALTER TABLE fleets DISABLE TRIGGER USER;
             INSERT INTO fleets
             SELECT copy.* FROM generate_series(1, {seconds} * {rate}) AS i
             JOIN crowd ON crowd.n = {sender}
             JOIN crowd AS friend ON friend.n = {receiver}
             JOIN planets AS home ON home.user_id = crowd.id
             JOIN planets AS there ON there.user_id = friend.id
             CROSS JOIN under_way AS template
             CROSS JOIN LATERAL (
                SELECT date_trunc('second', now()) + INTERVAL '3 seconds'
                       + i * INTERVAL '1 second' / {rate} AS at
             ) AS moment
             CROSS JOIN LATERAL jsonb_populate_record(NULL::fleets,
                to_jsonb(template) || jsonb_build_object(
                'id', nextval('fleets_id_seq'), 'user_id', crowd.id,
                'command_id', 'due-' || {first} || '-' || i, 'origin_planet_id', home.id,
                'origin_galaxy', home.galaxy, 'origin_system', home.system,
                'origin_position', home.position,
                'target_galaxy', there.galaxy, 'target_system', there.system,
                'target_position', there.position,
                'target_owner_id', friend.id, 'target_planet_id', there.id,
                'departed_at', at - INTERVAL '10 minutes', 'arrives_at', at,
                'unadjusted_arrives_at', at, 'phase_due_at', at)) AS copy;
             ALTER TABLE fleets ENABLE TRIGGER USER;"
        ),
    )
    .await;
    // Without a scan the shard was just looked at. With one, nothing was found
    // yet and the scan of the last day is at the start of a stage.
    run(
        world,
        "place of the scan",
        &match scan {
            Some(stage) => format!(
                "DELETE FROM antiabuse_findings; DELETE FROM moderation_cases;
                 UPDATE antiabuse_scan_state SET stage = '{stage}', done_until = 0, batch = 20,
                        pass_from = now() - INTERVAL '1 day', pass_until = now(),
                        looked_at = now() - INTERVAL '1 day'"
            ),
            None => "UPDATE antiabuse_scan_state SET stage = NULL, pass_from = NULL,
                            pass_until = NULL, done_until = 0, looked_at = now()"
                .to_string(),
        },
    )
    .await;
    let name = format!(
        "{rate} fleets a second, looked for every {fleet_interval} s, {} scan",
        scan.map_or("without a".to_string(), |stage| format!(
            "during the {stage} of a"
        ))
    );
    let start = || {
        Program(
            Command::new(env!("CARGO_BIN_EXE_app-scheduler-worker"))
                .env("DATABASE_URL", world.db.connection_url())
                .env("FLEET_SCHEDULER_INTERVAL_SECS", fleet_interval.to_string())
                .env("MOON_DESTROY_INTERVAL_SECS", fleet_interval.to_string())
                .env(
                    "ANTICHEAT_INTERVAL_SECS",
                    if scan.is_some() { "1" } else { "86400" },
                )
                .env("RUST_LOG", "warn")
                .env_remove("SCHEDULER_RUN_ONCE")
                .env_remove("REALTIME_GATEWAY_URL")
                // What goes wrong is written there, as WARN and ERROR only.
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        )
    };
    let programs: Vec<_> = (0..if crowded { 2 } else { 1 }).map(|_| start()).collect();
    // Players look at their planets meanwhile, which settles these.
    let crowd = world
        .client
        .query(
            "SELECT planets.user_id, planets.id FROM crowd
             JOIN planets ON planets.user_id = crowd.id WHERE crowd.n <= 10",
            &[],
        )
        .await
        .unwrap();
    let settling = crowded.then(|| {
        let database = world.db.database();
        tokio::spawn(async move {
            loop {
                for row in &crowd {
                    let (user, planet) = (row.get::<_, i32>(0), row.get::<_, i32>(1));
                    database
                        .gameplay_planet_for_user(&user.to_string(), &planet.to_string())
                        .await
                        .unwrap();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
    });
    let limit = Instant::now() + Duration::from_secs(seconds as u64 + 60);
    let left =
        format!("SELECT COUNT(*) FROM fleets WHERE id >= {first} AND arrival_resolved_at IS NULL");
    while world.number(&left).await > 0 {
        assert!(Instant::now() < limit, "{name}: fleets do not arrive");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    drop(programs);
    if let Some(settling) = settling {
        settling.abort();
    }
    // A failed attempt costs a fleet half a minute or more.
    let failures = world
        .client
        .query(
            &format!(
                "SELECT format('fleet %s: %s', fleet_id, payload) AS line
                 FROM fleet_mission_events
                 WHERE fleet_id >= {first} AND event_type = 'resolution_failed'"
            ),
            &[],
        )
        .await
        .unwrap();
    let failures: Vec<String> = failures.iter().map(|row| row.get("line")).collect();
    assert_eq!(failures, Vec::<String>::new(), "{name}: failed attempts");
    let jobs = world
        .client
        .query(
            "SELECT format('  %s: %s runs, longest %s s, %s s in all', task_type, COUNT(*),
                    round(MAX(took), 2), round(SUM(took), 1)) AS line
             FROM (SELECT task_type, EXTRACT(EPOCH FROM completed_at - created_at) AS took
                   FROM scheduled_tasks WHERE status = 'completed') AS tasks
             GROUP BY task_type ORDER BY SUM(took) DESC LIMIT 5",
            &[],
        )
        .await
        .unwrap();
    for job in jobs {
        println!("{}", job.get::<_, String>("line"));
    }
    run(world, "tasks forgotten", "DELETE FROM scheduled_tasks").await;
    let row = world
        .client
        .query_one(
            &format!(
                "SELECT COUNT(*), MAX(late)::FLOAT8, AVG(late)::FLOAT8,
                        (percentile_cont(0.99) WITHIN GROUP (ORDER BY late))::FLOAT8
                 FROM (SELECT EXTRACT(EPOCH FROM arrival_resolved_at - arrives_at) AS late
                       FROM fleets WHERE id >= {first}) AS fleets"
            ),
            &[],
        )
        .await
        .unwrap();
    let state = world
        .client
        .query_opt(
            "SELECT COALESCE(stage, 'between passes') || ', at ' || done_until || ', looked at '
                    || looked_at || ' of ' || now() FROM antiabuse_scan_state",
            &[],
        )
        .await
        .unwrap()
        .map(|row| row.get::<_, String>(0));
    println!(
        "{name}: {} fleets, late at most {:.2} s, 99 % {:.2} s, on average {:.2} s; scan: {state:?}",
        row.get::<_, i64>(0),
        row.get::<_, f64>(1),
        row.get::<_, f64>(3),
        row.get::<_, f64>(2),
    );
    row.get(1)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_of_a_whole_shard_is_short_and_fleets_stay_on_time() {
    let players = setting("ANTIABUSE_SCALE_PLAYERS", 300);
    let seconds = setting("ANTIABUSE_SCALE_SECONDS", 5);
    let world = World::create().await;
    // One real transport, of which every other fleet is a copy.
    world
        .stock(world.attacker.planet_id, "large_cargo = 100")
        .await;
    let mut input = world.mission("template", "transport", "planet", &[("large_cargo", 50)]);
    input.cargo_metal = 1_000;
    world.launch(input).await.unwrap();
    world
        .client
        .batch_execute("CREATE TEMP TABLE under_way AS SELECT * FROM fleets")
        .await
        .unwrap();
    for _ in 0..2 {
        world.make_due().await;
        world.tick().await;
    }
    println!("{players} players");
    run(
        &world,
        "players",
        &format!(
            "INSERT INTO users (username, email, password_hash, universe_id)
             SELECT 'crowd' || i, 'crowd' || i || '@example.test', 'x', 1
             FROM generate_series(1, {players}) AS i;
             CREATE TEMP TABLE crowd AS
                SELECT id, row_number() OVER (ORDER BY id)::INTEGER AS n FROM users
                WHERE username LIKE 'crowd%';
             CREATE UNIQUE INDEX ON crowd (n);
             INSERT INTO player_scores (user_id, total_score)
                SELECT id, 100 + (n * 7919) % 100000 FROM crowd
                ON CONFLICT (user_id) DO UPDATE SET total_score = EXCLUDED.total_score;
             INSERT INTO research (user_id) SELECT id FROM crowd ON CONFLICT DO NOTHING;
             INSERT INTO planets (user_id, universe_id, name, galaxy, system, position,
                    metal_mine, crystal_mine, solar_plant)
             SELECT id, 1, 'Home', 2 + n / 6986, 1 + (n % 6986) / 14, 1 + n % 14, 15, 12, 18
             FROM crowd;"
        ),
    )
    .await;
    // Forty flights each in the last five days, sixty before; one in ten to
    // somebody else.
    run(
        &world,
        "fleets",
        "ALTER TABLE fleets DISABLE TRIGGER USER;
         INSERT INTO fleets
         SELECT copy.* FROM crowd
         CROSS JOIN generate_series(1, 100) AS i
         JOIN crowd AS friend ON friend.n = 1 + (crowd.n + i) % (SELECT COUNT(*) FROM crowd)
         JOIN planets AS home ON home.user_id = crowd.id
         JOIN planets AS there ON there.user_id = friend.id
         JOIN fleets AS template ON template.id = (SELECT MIN(id) FROM fleets)
         CROSS JOIN LATERAL (
            SELECT now() - CASE WHEN i <= 40 THEN i * INTERVAL '3 hours'
                                ELSE (i - 30) * INTERVAL '12 hours' END
                         - (crowd.n * i * 37 % 7000) * INTERVAL '1 second' AS at
         ) AS moment
         CROSS JOIN LATERAL jsonb_populate_record(template, jsonb_build_object(
            'id', nextval('fleets_id_seq'), 'user_id', crowd.id,
            'command_id', 'copy-' || crowd.n || '-' || i, 'origin_planet_id', home.id,
            'mission_type', CASE i % 10 WHEN 0 THEN 'transport' WHEN 5 THEN 'harvest'
                                        ELSE 'expedition' END,
            'target_owner_id', CASE WHEN i % 10 = 0 THEN friend.id END,
            'target_kind', CASE i % 10 WHEN 0 THEN 'planet' WHEN 5 THEN 'debris'
                                       ELSE 'expedition_slot' END,
            'target_galaxy', there.galaxy, 'target_system', there.system,
            'target_position', there.position,
            'target_planet_id', CASE WHEN i % 10 = 0 THEN there.id END,
            'departed_at', at, 'arrives_at', at + INTERVAL '10 minutes',
            'unadjusted_arrives_at', at + INTERVAL '10 minutes',
            'phase_due_at', at + INTERVAL '20 minutes',
            'arrival_resolved_at', at + INTERVAL '10 minutes',
            'result', jsonb_build_object(
                CASE i % 10 WHEN 5 THEN 'collected' ELSE 'delivered' END, jsonb_build_object(
                'metal', 1000 * i, 'crystal', 500, 'deuterium', 0)))) AS copy;
         ALTER TABLE fleets ENABLE TRIGGER USER;",
    )
    .await;
    run(
        &world,
        "orders",
        "INSERT INTO shipyard_queue (planet_id, unit_type, quantity, start_time, end_time,
                metal_cost, crystal_cost, deuterium_cost, status, ordered_at)
         SELECT home.id, 'light_fighter', 1, now() - i * INTERVAL '5 hours', now(), 0, 0, 0,
                'completed', now() - i * INTERVAL '5 hours'
         FROM crowd JOIN planets AS home ON home.user_id = crowd.id
         CROSS JOIN generate_series(1, 60) AS i;
         INSERT INTO research_queue (user_id, planet_id, research_type, level, start_time,
                end_time, metal_cost, crystal_cost, deuterium_cost, status)
         SELECT crowd.id, home.id, 'energy_technology', 1, now() - i * INTERVAL '1 day', now(),
                0, 0, 0, 'completed'
         FROM crowd JOIN planets AS home ON home.user_id = crowd.id
         CROSS JOIN generate_series(1, 30) AS i;",
    )
    .await;
    // Alliances of fifty with a deposit a day each and a withdrawal a day by
    // each of three leaders; two sign-ins each, some from a common network.
    run(
        &world,
        "treasuries and sessions",
        "INSERT INTO alliances (name, tag, founder_id)
         SELECT 'Crowd ' || n, 'C' || n, id FROM crowd WHERE n % 50 = 1;
         INSERT INTO alliance_treasury_entries (alliance_id, user_id, kind, metal, crystal,
                deuterium, metal_after, crystal_after, deuterium_after, created_at)
         SELECT alliance.id, member.id, CASE WHEN step = 1 THEN 'deposit' ELSE 'withdrawal' END,
                CASE WHEN step = 1 THEN 3000 ELSE 40000 END, 0, 0,
                CASE WHEN step = 1 THEN 1000000 ELSE 900000 END, 0, 0,
                now() - day * INTERVAL '1 day' + step * INTERVAL '1 hour'
         FROM alliances AS alliance
         JOIN crowd AS founder ON founder.id = alliance.founder_id
         JOIN crowd AS member ON member.n BETWEEN founder.n AND founder.n + 49
         CROSS JOIN generate_series(1, 14) AS day
         CROSS JOIN generate_series(1, 2) AS step
         WHERE step = 1 OR member.n < founder.n + 3
         ORDER BY alliance.id, day DESC, step;
         INSERT INTO antiabuse_access (user_id, universe_id, day, network_digest, device_digest)
         SELECT id, 1, (now() AT TIME ZONE 'UTC')::DATE - day,
                sha256((n / (1 + n % 3))::TEXT::BYTEA), ''
         FROM crowd CROSS JOIN generate_series(0, 29) AS day ON CONFLICT DO NOTHING;
         ANALYZE;",
    )
    .await;
    // Two battles a day each, and half a month of what was kept before.
    run(
        &world,
        "battles and passages",
        "WITH battle AS (
            INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy,
                    planet_system, planet_position, rounds, winner, attacker_losses,
                    defender_losses, fought_at)
            SELECT 1, crowd.id, victim.id, there.galaxy, there.system, there.position, '[]',
                   'attacker', '{}', '{}', now() - i * INTERVAL '12 hours'
            FROM crowd CROSS JOIN generate_series(1, 14) AS i
            JOIN crowd AS victim ON victim.n = 1 + (crowd.n + i) % (SELECT COUNT(*) FROM crowd)
            JOIN planets AS there ON there.user_id = victim.id
            RETURNING id, attacker_id, defender_id)
         INSERT INTO combat_report_participants (report_id, side, slot, user_id, technology, forces,
                losses, cargo_capacity, cargo_kept, loot_metal)
         SELECT battle.id, side, 0, CASE side WHEN 'attacker' THEN attacker_id ELSE defender_id END,
                '{}', '{\"cruiser\": 50}', '{\"cruiser\": 1}', 40000, 0,
                CASE side WHEN 'attacker' THEN 20000 ELSE 0 END
         FROM battle CROSS JOIN (VALUES ('attacker'), ('defender')) AS part (side);
         INSERT INTO antiabuse_passages (from_id, to_id, way, at, value)
         SELECT crowd.id, friend.id, (ARRAY['transport', 'trade', 'depot'])[1 + i % 3],
                now() - i * INTERVAL '9 hours', 20000
         FROM crowd CROSS JOIN generate_series(1, 40) AS i
         JOIN crowd AS friend ON friend.n = 1 + (crowd.n + i % 7) % (SELECT COUNT(*) FROM crowd)
         WHERE crowd.id <> friend.id;
         INSERT INTO antiabuse_request_days (user_id, day, orders, ordered, opened)
         SELECT id, current_date - day, 40, 1, 1 FROM crowd CROSS JOIN generate_series(0, 20) AS day;
         ANALYZE;",
    )
    .await;
    // The first pass looks at seven days. Later ones, every five minutes, at what
    // is new, with the overlap of fifteen.
    for (name, limit) in [
        ("first pass", 600.0),
        ("second pass", 30.0),
        ("third pass", 30.0),
    ] {
        if name != "first pass" {
            world
                .client
                .batch_execute(
                    "UPDATE antiabuse_scan_state SET looked_at = looked_at - INTERVAL '5 minutes'",
                )
                .await
                .unwrap();
        }
        let start = Instant::now();
        let (mut slices, mut longest, mut found) = (0, 0.0_f64, 0);
        // By the stage in which a slice began.
        let mut stages = BTreeMap::<String, f64>::new();
        loop {
            let stage: String = world
                .client
                .query_one(
                    "SELECT COALESCE(MAX(stage), 'access') FROM antiabuse_scan_state",
                    &[],
                )
                .await
                .unwrap()
                .get(0);
            let slice_start = Instant::now();
            let slice = world
                .database
                .antiabuse_slice(Duration::from_millis(300), Duration::from_secs(60))
                .await
                .unwrap();
            assert_eq!((slice.pass.left_out, slice.pass.failed), (0, 0));
            let caught_up = slice.passes_done == 0
                && world
                    .number(
                        "SELECT COUNT(*) FROM antiabuse_scan_state WHERE stage IS NULL
                           AND looked_at > now() - INTERVAL '60 seconds'",
                    )
                    .await
                    == 1;
            if caught_up {
                break;
            }
            slices += 1;
            found += slice.pass.findings;
            longest = longest.max(slice_start.elapsed().as_secs_f64());
            *stages.entry(stage).or_default() += slice_start.elapsed().as_secs_f64();
        }
        let took = start.elapsed().as_secs_f64();
        println!(
            "{name}: {took:.2} s of work in {slices} slices, the longest {longest:.2} s, \
             {found} findings; seconds by stage: {stages:.1?}"
        );
        assert!(took < limit, "{name}: {took} s");
        assert!(longest < 1.5, "{name}: a slice of {longest} s");
    }
    // The players above start about one flight a second for each 10,000, which
    // makes two arrivals and returns.
    for load in [(2, 1), (5, 1), (2, 10)] {
        let alone = lateness(&world, seconds, load, None, false).await;
        for stage in ["transports", "battles", "detours", "automation", "hidden"] {
            let during = lateness(&world, seconds, load, Some(stage), false).await;
            assert!(
                during < alone.max(f64::from(load.1)) + 2.0,
                "{during} s late during a scan, {alone} s without"
            );
        }
    }
    for round in 1..=setting("ANTIABUSE_SCALE_ROUNDS", 1) {
        let stage = ["transports", "automation", "battles", "detours"][round as usize % 4];
        println!("round {round}");
        let late = lateness(&world, seconds, (15, 1), Some(stage), true).await;
        assert!(late < 25.0, "a fleet was put aside for {late} s");
    }
}
