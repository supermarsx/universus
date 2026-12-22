//! How long one look at a whole shard takes. A small shard unless
//! `ANTIABUSE_SCALE_PLAYERS` says otherwise; `--nocapture` prints the times.

mod fleet_support;

use std::time::Instant;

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

#[tokio::test(flavor = "multi_thread")]
async fn a_pass_over_a_whole_shard_is_short() {
    let players: i32 = std::env::var("ANTIABUSE_SCALE_PLAYERS").map_or(300, |value| {
        value.parse().expect("ANTIABUSE_SCALE_PLAYERS is a number")
    });
    let world = World::create().await;
    // One real transport, of which every other fleet is a copy.
    world
        .stock(world.attacker.planet_id, "large_cargo = 100")
        .await;
    let mut input = world.mission("template", "transport", "planet", &[("large_cargo", 50)]);
    input.cargo_metal = 1_000;
    world.launch(input).await.unwrap();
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
            'mission_type', CASE WHEN i % 10 = 0 THEN 'transport' ELSE 'expedition' END,
            'target_owner_id', CASE WHEN i % 10 = 0 THEN friend.id END,
            'target_kind', CASE WHEN i % 10 = 0 THEN 'planet' ELSE 'expedition_slot' END,
            'target_planet_id', CASE WHEN i % 10 = 0 THEN there.id END,
            'departed_at', at, 'arrives_at', at + INTERVAL '10 minutes',
            'unadjusted_arrives_at', at + INTERVAL '10 minutes',
            'phase_due_at', at + INTERVAL '20 minutes',
            'arrival_resolved_at', at + INTERVAL '10 minutes',
            'result', jsonb_build_object('delivered', jsonb_build_object(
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
    // The first pass looks at six hours of transfers. Later ones, every five minutes, at
    // what is new, with the overlap of fifteen.
    for (name, limit) in [
        ("first pass", 600.0),
        ("second pass", 60.0),
        ("third pass", 60.0),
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
        let done = world.database.antiabuse_pass().await.unwrap();
        let seconds = start.elapsed().as_secs_f64();
        println!("{name}: {seconds:.2} s, {done:?}");
        assert!(!done.skipped && seconds < limit, "{name}: {seconds} s");
    }
    let plan = world
        .client
        .query(
            "EXPLAIN (ANALYZE, BUFFERS OFF, COSTS OFF)
             SELECT user_id FROM fleets
             WHERE departed_at > now() - INTERVAL '120 hours' AND mission_type <> 'trade'
             UNION ALL
             SELECT user_id FROM research_queue
             WHERE start_time > (now() - INTERVAL '120 hours')::TIMESTAMP
             UNION ALL
             SELECT planet_id FROM shipyard_queue WHERE ordered_at > now() - INTERVAL '120 hours'",
            &[],
        )
        .await
        .unwrap();
    for line in plan {
        println!("  {}", line.get::<_, String>(0));
    }
}
