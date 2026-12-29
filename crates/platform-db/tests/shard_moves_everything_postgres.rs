//! A universe with a row in every table that a universe can have goes to
//! another database and back (SHD-016).

mod privacy_support;

use std::collections::BTreeMap;

use platform_db::{
    AbandonBlocker, ChatPage, FleetLaunchInput, FleetSourceKind, MessageBox, ShardConnection,
    ShardMovePhase, ShardRouter, UniverseActor, UniverseCreateInput, UniverseMover, DATA_INVENTORY,
};
use platform_testkit::TestDatabase;
use privacy_support::fill_in_universe;
use tokio_postgres::Client;

struct Two {
    dbs: [TestDatabase; 2],
    clients: [Client; 2],
    router: ShardRouter,
    moved: i64,
    stays: i64,
}

fn connection(shard_id: &str, database_url: String) -> ShardConnection {
    ShardConnection {
        shard_id: shard_id.to_string(),
        database_url,
    }
}

impl Two {
    async fn open() -> Self {
        let dbs = [TestDatabase::create().await, TestDatabase::create().await];
        let router = ShardRouter::connect(
            Some(&dbs[0].connection_url()),
            &[
                connection("shard-1", dbs[0].connection_url()),
                connection("shard-2", dbs[1].connection_url()),
            ],
            vec![7; 32],
        )
        .unwrap();
        router.start().await.unwrap();
        for shard in router.shards() {
            router.maintain_shard(shard).await.unwrap();
        }
        let clients = [dbs[0].client().await, dbs[1].client().await];
        let mut ids = [0; 2];
        for (id, name) in ids.iter_mut().zip(["Moved", "Stays"]) {
            *id = dbs[0]
                .database()
                .create_universe(
                    UniverseCreateInput {
                        name: name.to_string(),
                        speed: 3,
                        registration_open: true,
                        seed: Some(42),
                    },
                    UniverseActor {
                        user_id: 7,
                        universe_id: Some(1),
                    },
                )
                .await
                .unwrap()
                .id;
            clients[0]
                .batch_execute(&format!(
                    "UPDATE universes SET state = 'online', maintenance_started_at = NULL
                     WHERE id = {id};
                     INSERT INTO users (username, email, password_hash, universe_id)
                     SELECT 'u{id}_' || i, 'u{id}_' || i || '@example.test', 'x', {id}
                     FROM generate_series(1, 4) AS i"
                ))
                .await
                .unwrap();
        }
        for shard in router.shards() {
            router.maintain_shard(shard).await.unwrap();
        }
        Self {
            dbs,
            clients,
            router,
            moved: ids[0],
            stays: ids[1],
        }
    }

    async fn people(&self, universe: i64) -> Vec<i32> {
        self.clients[0]
            .query(
                "SELECT id FROM users WHERE universe_id = $1 ORDER BY id",
                &[&universe],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect()
    }

    fn mover(&self, holder: &str) -> UniverseMover {
        UniverseMover::new(
            self.router.clone(),
            &[
                connection("shard-1", self.dbs[0].owner_url()),
                connection("shard-2", self.dbs[1].owner_url()),
            ],
        )
        .unwrap()
        .alone(holder)
    }

    async fn go(&self, from: &str, to: &str) {
        let plan = self
            .router
            .plan_universe_move(self.moved, to)
            .await
            .unwrap();
        assert_eq!(plan.blockers, [], "from {from} to {to}");
        self.clients[0]
            .execute(
                "INSERT INTO shard_moves (universe_id, source_shard_id, target_shard_id)
                 VALUES ($1, $2, $3)",
                &[&self.moved, &from, &to],
            )
            .await
            .unwrap();
        let ended = self.mover(to).work().await;
        let ended = ended.expect("the move").expect("a move");
        assert_eq!(
            (ended.phase, ended.last_error.as_deref()),
            (ShardMovePhase::Done, None),
            "from {from} to {to}"
        );
    }
}

/// The tables that a move takes along, with the rows of a universe: name,
/// condition, whether the row stays as well.
async fn rules(client: &Client, universe: &[i64]) -> Vec<(String, String, bool)> {
    let ids: Vec<String> = universe.iter().map(i64::to_string).collect();
    let ids = format!("'{{{}}}'::BIGINT[]", ids.join(","));
    client
        .query(
            "SELECT table_name, COALESCE(condition, 'TRUE'), kind = 'shared'
             FROM universe_move_rules() WHERE kind IN ('universe', 'shared') ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| {
            let condition: String = row.get(1);
            (row.get(0), condition.replace("$1", &ids), row.get(2))
        })
        .collect()
}

/// Number and checksum of the rows of a universe, by table.
async fn rows(client: &Client, universe: &[i64]) -> BTreeMap<String, (i64, String)> {
    let mut found = BTreeMap::new();
    for (table, condition, _) in rules(client, universe).await {
        // When a universe was last changed is about the move itself.
        let text = if table == "universes" {
            "(to_jsonb(item) - 'updated_at')::TEXT"
        } else {
            "item::TEXT"
        };
        let row = client
            .query_one(
                &format!(
                    "SELECT COUNT(*), COALESCE(md5(string_agg({text}, '|' ORDER BY {text})), '')
                     FROM (SELECT * FROM public.{table} WHERE {condition}) AS item"
                ),
                &[],
            )
            .await
            .unwrap_or_else(|error| panic!("{table}: {error:?}"));
        found.insert(table, (row.get(0), row.get(1)));
    }
    found
}

/// Gives the rows that were just written a partner in the same universe, where
/// the filler had only a number that it made up. `other` is staff in them.
fn tidied(universe: i64, person: i32, other: i32, first: i64) -> String {
    let latest = "(SELECT MAX(id) FROM alliances WHERE id < 800000)";
    let staff: String = [
        ("mcp_approvals", "user_id", person),
        ("privacy_admin_decisions", "admin_user_id", other),
        ("privacy_retention_settings", "changed_by_admin_id", other),
        ("staff_views", "staff_id", other),
    ]
    .iter()
    .map(|(table, column, id)| {
        format!(
            "UPDATE {table} SET {column} = {id}
             WHERE NOT EXISTS (SELECT 1 FROM users WHERE users.id = {column});"
        )
    })
    .collect();
    format!(
        "SET session_replication_role = replica;
         {staff}
         UPDATE alliance_wars SET attacker_alliance_id = {latest}, defender_alliance_id = {first}
         WHERE NOT EXISTS (SELECT 1 FROM alliances WHERE id = defender_alliance_id);
         UPDATE diplomatic_proposals SET from_alliance_id = {first}, to_alliance_id = {latest}
         WHERE NOT EXISTS (SELECT 1 FROM alliances WHERE id = to_alliance_id);
         UPDATE diplomatic_relations AS relation
         SET alliance_id = CASE WHEN place = 1 THEN {first} ELSE {latest} END,
             target_alliance_id = CASE WHEN place = 1 THEN {latest} ELSE {first} END
         FROM (SELECT id, row_number() OVER (ORDER BY id) AS place FROM diplomatic_relations
               WHERE NOT EXISTS (SELECT 1 FROM alliances WHERE id = target_alliance_id)) AS made
         WHERE made.id = relation.id;
         UPDATE moons SET universe_id = {universe}, planet_id = COALESCE(
             (SELECT MAX(id) FROM planets WHERE universe_id = {universe}
              AND user_id = moons.user_id),
             (SELECT MAX(id) FROM planets WHERE universe_id = {universe}))
         WHERE NOT EXISTS (SELECT 1 FROM planets AS planet WHERE planet.id = moons.planet_id
                           AND planet.universe_id = moons.universe_id);
         UPDATE premium_gifts AS gift SET purchase_id = bought.id
         FROM (SELECT id, row_number() OVER (ORDER BY id) AS place FROM premium_gifts
               WHERE NOT EXISTS (SELECT 1 FROM premium_purchases WHERE id = purchase_id)) AS made
         JOIN (SELECT id, row_number() OVER (ORDER BY id DESC) AS place
               FROM premium_purchases) AS bought ON bought.place = made.place
         WHERE made.id = gift.id;
         UPDATE season_passes SET ladder_id = ladders.id FROM ladders
         WHERE user_id = {person} AND code = 'season-{first}';
         UPDATE ladder_entries SET ladder_id = ladders.id FROM ladders
         WHERE user_id = {person} AND code = 'season-{first}';
         UPDATE shop_discount_uses SET code_id = 900000;
         INSERT INTO analytics_events (event_type, user_id) VALUES ('sign_in', {person});
         SET session_replication_role = origin;"
    )
}

/// Foreign keys whose rows are not there; the filler works without checks.
async fn dangling(client: &Client) -> Vec<String> {
    let keys = client
        .query(
            "SELECT key.conrelid::REGCLASS::TEXT, key.confrelid::REGCLASS::TEXT, key.conname::TEXT,
                    string_agg(format('child.%I = parent.%I', own.attname, target.attname), ' AND '),
                    string_agg(format('child.%I IS NOT NULL', own.attname), ' AND ')
             FROM pg_constraint AS key
             CROSS JOIN LATERAL unnest(key.conkey, key.confkey) AS pair (own, target)
             JOIN pg_attribute AS own ON own.attrelid = key.conrelid AND own.attnum = pair.own
             JOIN pg_attribute AS target
               ON target.attrelid = key.confrelid AND target.attnum = pair.target
             WHERE key.contype = 'f' AND key.connamespace = 'public'::REGNAMESPACE
             GROUP BY key.oid ORDER BY 1, 3",
            &[],
        )
        .await
        .unwrap();
    let mut found = Vec::new();
    for key in keys {
        let (child, parent, name): (String, String, String) = (key.get(0), key.get(1), key.get(2));
        let (joined, present): (String, String) = (key.get(3), key.get(4));
        let count: i64 = client
            .query_one(
                &format!(
                    "SELECT COUNT(*) FROM {child} AS child WHERE {present}
                       AND NOT EXISTS (SELECT 1 FROM {parent} AS parent WHERE {joined})"
                ),
                &[],
            )
            .await
            .unwrap()
            .get(0);
        if count > 0 {
            found.push(format!("{name}: {count} of {child} without {parent}"));
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_universe_with_a_row_in_every_table_moves_there_and_back() {
    let two = Two::open().await;
    let client = &two.clients[0];
    // With the universes that were merged into them.
    let (leaving, staying) = ([two.moved, 820_000, 830_000], [two.stays, 810_000]);
    let mut tables: Vec<String> = rules(client, &leaving)
        .await
        .into_iter()
        .map(|(table, ..)| table)
        // Written below, or with the universe.
        .filter(|table| {
            ![
                "universes",
                "universe_merges",
                "chat_channels",
                "production_rate_changes",
                "communication_channel_policies",
                "mcp_clients",
            ]
            .contains(&table.as_str())
        })
        .collect();
    // What stays with the database, and names a person all the same.
    tables.extend(
        client
            .query(
                "SELECT table_name FROM universe_move_rules()
                 WHERE kind = 'shard' AND table_name NOT LIKE 'directory\\_%'",
                &[],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get::<_, String>(0))
            .filter(|table| {
                DATA_INVENTORY
                    .iter()
                    .any(|known| known.name == table && !known.people.is_empty())
            }),
    );
    let (mine, theirs) = (two.people(two.moved).await, two.people(two.stays).await);
    // First those who stay, among themselves. Then those who leave, with people
    // who stay and among themselves.
    let mut faults = Vec::new();
    client
        .batch_execute(
            "INSERT INTO ad_campaigns (name, starts_at, placements, text_language, title, action,
                                       link_url, link_host)
             VALUES ('Campaign', now(), '{top}', 'en-US', 'Title', 'visit', 'https://ad.example',
                     'ad.example');
             INSERT INTO promotion_codes (id, code, kind, amount, starts_at, ends_at)
             OVERRIDING SYSTEM VALUE
             VALUES (900000, 'FILLER', 'dark_matter', 5, now(), now() + INTERVAL '1 day');
             INSERT INTO score_checks (checked_on, players) VALUES (CURRENT_DATE, 1)",
        )
        .await
        .unwrap();
    for (universe, person, other, first) in [
        (two.stays, theirs[1], theirs[3], 810_000),
        (two.moved, mine[1], mine[3], 820_000),
        (two.moved, mine[2], mine[3], 830_000),
    ] {
        client
            .batch_execute(&format!(
                "INSERT INTO alliances (id, name, tag, founder_id)
                 VALUES ({first}, 'Alliance {first}', 'A{first}', {person});
                 INSERT INTO bot_profiles (user_id, personality_type)
                 VALUES ({person}, 'solo_survivor');
                 INSERT INTO universes (id, name, speed, registration_open, seed, state, closed_at,
                                        merged_into)
                 VALUES ({first}, 'Joined {first}', 1, FALSE, 1, 'closed', now(), {universe});
                 INSERT INTO universe_merges (source_id, target_id, plan, phase, completed_at)
                 VALUES ({first}, {universe}, '{{}}', 'done', now());
                 INSERT INTO production_rate_changes
                    (rate, universe_id, value_before, value_after, changed_at)
                 VALUES ('universe.speed', {universe}, 1, 3, now());
                 INSERT INTO communication_channel_policies
                    (universe_id, channel, category, provider_key)
                 VALUES ({universe}, 'email', 'marketing', 'log') ON CONFLICT DO NOTHING;
                 INSERT INTO ladders (code, name, description, start_time, end_time, universe_id)
                 VALUES ('season-{first}', 'Season', 'Points', now(), now() + INTERVAL '1 day',
                         {universe});
                 INSERT INTO privacy_retention_runs
                    (actor_type, actor_user_id, universe_id, reason_code, artifacts_purged,
                     request_payloads_redacted, privacy_outbox_rows_deleted,
                     communication_evidence_redacted, communication_events_deleted)
                 VALUES ('admin', {person}, {universe}, 'policy_change', 1, 2, 3, 4, 5);
                 INSERT INTO staff_audit_log (source, actor_user_id, universe_id, action, result)
                 VALUES ('admin', {person}, {universe}, 'player.warn', 'done')"
            ))
            .await
            .unwrap();
        faults.extend(fill_in_universe(client, universe, person, other, first, &tables).await);
        // Rows that the filler could not find the other end of.
        client
            .batch_execute(&tidied(universe, person, other, first))
            .await
            .unwrap();
    }
    // Staff act in universes where they have no account; players never do.
    let staff = theirs[0];
    client
        .batch_execute(&format!(
            "SET session_replication_role = replica;
             UPDATE moderation_cases SET assigned_to = {staff} WHERE universe_id = {moved};
             UPDATE privacy_admin_decisions SET admin_user_id = {staff} WHERE universe_id = {moved};
             UPDATE privacy_legal_holds SET placed_by = {staff} WHERE universe_id = {moved};
             UPDATE privacy_retention_settings SET changed_by_admin_id = {staff}
             WHERE universe_id = {moved};
             UPDATE staff_audit_log SET actor_user_id = {staff} WHERE universe_id = {moved};
             UPDATE staff_views SET staff_id = {staff} WHERE universe_id = {moved};
             SET session_replication_role = origin",
            moved = two.moved,
        ))
        .await
        .unwrap();
    assert_eq!(faults, Vec::<String>::new(), "\n{}", faults.join("\n"));
    two.mover("common")
        .copy_common_tables("shard-2")
        .await
        .unwrap();
    let loose = dangling(client).await;
    assert_eq!(loose, Vec::<String>::new(), "\n{}", loose.join("\n"));

    let moved = rows(client, &leaving).await;
    let empty: Vec<&String> = moved
        .iter()
        .filter(|(_, (count, _))| *count == 0)
        .map(|(table, _)| table)
        .collect();
    assert_eq!(empty, Vec::<&String>::new(), "tables without a row");
    let stays = rows(client, &staying).await;

    two.go("shard-1", "shard-2").await;
    assert_eq!(rows(&two.clients[1], &leaving).await, moved);
    assert_eq!(rows(client, &staying).await, stays);
    for (table, condition, shared) in rules(client, &leaving).await {
        let left: i64 = client
            .query_one(
                &format!("SELECT COUNT(*) FROM public.{table} WHERE {condition}"),
                &[],
            )
            .await
            .unwrap()
            .get(0);
        assert!(shared || left == 0, "{table}: {left} rows stayed");
    }
    for client in &two.clients {
        assert_eq!(dangling(client).await, Vec::<String>::new());
    }

    two.go("shard-2", "shard-1").await;
    assert_eq!(rows(client, &leaving).await, moved);
    assert_eq!(rows(client, &staying).await, stays);
    for client in &two.clients {
        assert_eq!(dangling(client).await, Vec::<String>::new());
    }
}

/// What V5 did: an alliance is founded, its people write to each other, and the
/// universe moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_chat_of_an_alliance_goes_along() {
    let two = Two::open().await;
    let founder = two.people(two.moved).await[0];
    two.clients[0]
        .batch_execute(&format!(
            "INSERT INTO alliances (id, name, tag, founder_id) VALUES (7, 'North', 'NTH', {founder});
             INSERT INTO chat_messages (channel_id, user_id, message)
             SELECT id, {founder}, 'hello' FROM chat_channels WHERE alliance_id = 7"
        ))
        .await
        .unwrap();
    two.go("shard-1", "shard-2").await;
    let lines = "SELECT COUNT(*) FROM chat_messages
                 JOIN chat_channels ON chat_channels.id = channel_id WHERE alliance_id = 7";
    let count = |shard: usize| {
        let client = &two.clients[shard];
        async move { client.query_one(lines, &[]).await.unwrap().get::<_, i64>(0) }
    };
    assert_eq!((count(0).await, count(1).await), (0, 1));
    two.go("shard-2", "shard-1").await;
    assert_eq!((count(0).await, count(1).await), (1, 0));
}

/// FLT-027. Three fleets land at one place at the same moment. The second was
/// launched on shard 2 and has the highest number of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleets_at_one_place_land_in_their_order_after_a_move() {
    let two = Two::open().await;
    let (people, universe) = (two.people(two.moved).await, two.moved);
    let mut planets = Vec::new();
    for (person, position) in people[..2].iter().zip([4, 8]) {
        let planet: i32 = two.clients[0]
            .query_one(
                "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position,
                                      small_cargo, metal, deuterium)
                 VALUES ($1, $2, 'Place', 1, 30, $3, 50, 100000, 100000) RETURNING id",
                &[person, &universe, &position],
            )
            .await
            .unwrap()
            .get(0);
        planets.push(planet);
    }
    let sender = people[0];
    two.clients[0]
        .execute(
            "INSERT INTO research (user_id, computer_technology, combustion_drive)
             VALUES ($1, 10, 6)
             ON CONFLICT (user_id) DO UPDATE SET computer_technology = 10, combustion_drive = 6",
            &[&sender],
        )
        .await
        .unwrap();
    let launch = |shard: usize, key: &'static str| {
        let (database, origin) = (two.dbs[shard].database(), planets[0]);
        async move {
            let sent = database.launch_fleet(FleetLaunchInput {
                user_id: sender.to_string(),
                universe_id: universe,
                command_id: key.to_string(),
                mission_type: "transport".to_string(),
                source_kind: FleetSourceKind::Planet,
                origin_planet_id: origin.to_string(),
                origin_moon_id: None,
                target_kind: "planet".to_string(),
                target_galaxy: 1,
                target_system: 30,
                target_position: 8,
                acs_group_id: None,
                ships: BTreeMap::from([("small_cargo".to_string(), 5)]),
                cargo_metal: 100,
                cargo_crystal: 0,
                cargo_deuterium: 0,
                speed_percent: 10,
                hold_seconds: 0,
            });
            // The next one is launched in a later second.
            let id = sent.await.unwrap().mission.id;
            tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
            id
        }
    };
    // All arrive in the same moment, which is over.
    let arrive = |shard: usize| {
        let client = &two.clients[shard];
        async move {
            client
                .batch_execute(&format!(
                    "SET session_replication_role = replica;
                     UPDATE fleets SET departed_at = departed_at - INTERVAL '2 hours',
                         arrives_at = now() - INTERVAL '1 hour',
                         unadjusted_arrives_at = now() - INTERVAL '1 hour',
                         phase_due_at = now() - INTERVAL '1 hour',
                         returns_at = now() + INTERVAL '1 hour'
                     WHERE universe_id = {universe} AND status = 'outbound';
                     SET session_replication_role = origin"
                ))
                .await
                .unwrap();
        }
    };

    let first = launch(0, "first").await;
    two.go("shard-1", "shard-2").await;
    let second = launch(1, "second").await;
    two.go("shard-2", "shard-1").await;
    let third = launch(0, "third").await;
    let number = |id: &str| id.parse::<i32>().unwrap();
    assert!(number(&second) > number(&third), "{second} {third}");
    arrive(0).await;
    let landed = two.dbs[0]
        .database()
        .process_due_fleet_missions("worker", 100, 30)
        .await
        .unwrap();
    assert_eq!(landed.errors, Vec::<String>::new());
    assert_eq!(landed.fleet_ids, [first, second, third]);
}

/// Each shard gives numbers out of its own range. What came into being on
/// shard 2 keeps the higher numbers when the universe is back, and is still
/// older than what comes afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_new_comes_first_after_a_universe_came_back() {
    let two = Two::open().await;
    let people = two.people(two.moved).await;
    let (writer, reader) = (people[0], people[1]);
    let universe = two.moved;
    let write = |shard: usize, text: &'static str| {
        let client = &two.clients[shard];
        async move {
            client
                .batch_execute(&format!(
                    "INSERT INTO messages
                        (from_user_id, to_user_id, subject, content, message_type, sent_at)
                     VALUES ({writer}, {reader}, '{text}', '{text}', 'player_message',
                             clock_timestamp());
                     INSERT INTO chat_messages (channel_id, user_id, message, sent_at)
                     SELECT id, {writer}, '{text}', clock_timestamp() FROM chat_channels
                     WHERE universe_id = {universe} AND channel_type = 'global';
                     INSERT INTO dark_matter_ledger
                        (universe_id, user_id, amount, balance_after, kind, reason)
                     VALUES ({universe}, {writer}, 5, 0, 'staff_adjustment', '{text}');"
                ))
                .await
                .unwrap();
        }
    };
    let settle = |shard: usize, system: i32| {
        let client = &two.clients[shard];
        async move {
            let planet: i32 = client
                .query_one(
                    "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
                     VALUES ($1, $2, 'Place', 1, $3, 5) RETURNING id",
                    &[&writer, &universe, &system],
                )
                .await
                .unwrap()
                .get(0);
            planet.to_string()
        }
    };
    let order = |shard: usize, planet: String, level: i32| {
        let client = &two.clients[shard];
        async move {
            client
                .batch_execute(&format!(
                    "INSERT INTO construction_queue (planet_id, location_type, building_type, level,
                        start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status)
                     VALUES ({planet}, 'planet', 'metal_mine', {level}, clock_timestamp(),
                        clock_timestamp() + INTERVAL '1 hour', 1, 1, 0, 'waiting')"
                ))
                .await
                .unwrap();
        }
    };

    write(0, "first").await;
    two.go("shard-1", "shard-2").await;
    write(1, "second").await;
    write(1, "third").await;
    let home = settle(1, 40).await;
    order(1, home.clone(), 7).await;
    two.go("shard-2", "shard-1").await;
    write(0, "fourth").await;
    write(0, "fifth").await;
    let colony = settle(0, 41).await;
    order(0, home.clone(), 8).await;
    assert!(colony.parse::<i32>().unwrap() < home.parse::<i32>().unwrap());

    let database = two.dbs[0].database();
    let newest_first = ["fifth", "fourth", "third", "second", "first"];
    // One at a time: each page goes on from the last row of the one before.
    let (mut before, mut read) = (None, Vec::new());
    while let [message] = &database
        .list_player_messages(reader, MessageBox::Inbox, None, before, 1)
        .await
        .unwrap()[..]
    {
        read.push((message.subject.clone(), message.id));
        before = Some(message.id);
    }
    assert_eq!(
        read.iter().map(|(text, _)| &text[..]).collect::<Vec<_>>(),
        newest_first
    );
    // "Up to here" is a place in that list too.
    let marked = database
        .mark_player_messages_read(reader, None, read[2].1)
        .await
        .unwrap();
    assert_eq!((marked, unread(&two, reader).await), (3, 2));

    let channel: i32 = two.clients[0]
        .query_one(
            "SELECT id FROM chat_channels WHERE universe_id = $1 AND channel_type = 'global'",
            &[&universe],
        )
        .await
        .unwrap()
        .get(0);
    let page = |page: ChatPage| {
        let database = &database;
        async move {
            let history = database
                .chat_history(reader, channel, page, Some(2))
                .await
                .unwrap();
            let lines: Vec<_> = history
                .lines
                .into_iter()
                .map(|line| (line.text, line.id))
                .collect();
            (lines, history.has_more)
        }
    };
    let texts = |lines: &[(String, i64)]| {
        lines
            .iter()
            .map(|(text, _)| text.clone())
            .collect::<Vec<_>>()
    };
    let (latest, more) = page(ChatPage::Latest).await;
    assert_eq!(
        (texts(&latest), more),
        (vec!["fourth".into(), "fifth".into()], true)
    );
    let (middle, more) = page(ChatPage::Before(latest[0].1)).await;
    assert_eq!(
        (texts(&middle), more),
        (vec!["second".into(), "third".into()], true)
    );
    let (since, more) = page(ChatPage::After(middle[1].1)).await;
    assert_eq!(
        (texts(&since), more),
        (vec!["fourth".into(), "fifth".into()], false)
    );

    let (mut before, mut balances) = (None, Vec::new());
    while let [entry] = &database
        .dark_matter_entries(writer, before, 1)
        .await
        .unwrap()[..]
    {
        balances.push(entry.balance_after);
        before = Some(entry.id);
    }
    assert!(
        balances.windows(2).all(|pair| pair[0] == pair[1] + 5),
        "the balances do not follow each other: {balances:?}"
    );

    // The oldest planet is the home and comes first, whatever its number is.
    let planets = database
        .gameplay_planets_for_user(&writer.to_string())
        .await
        .unwrap();
    assert_eq!(
        planets.iter().map(|planet| &planet.id).collect::<Vec<_>>(),
        [&home, &colony]
    );
    let blockers = |planet: String| {
        let database = &database;
        async move {
            database
                .preview_abandon_colony(&writer.to_string(), &planet)
                .await
                .unwrap()
                .blockers
        }
    };
    assert_eq!(blockers(home.clone()).await, [AbandonBlocker::HomePlanet]);
    assert_eq!(blockers(colony).await, []);
    // The level that was ordered first is built first.
    let waiting = database
        .gameplay_construction_queue_for_user(&writer.to_string())
        .await
        .unwrap();
    assert_eq!(
        waiting
            .iter()
            .map(|order| order.target_level)
            .collect::<Vec<_>>(),
        [Some(7), Some(8)]
    );
}

async fn unread(two: &Two, reader: i32) -> i64 {
    two.clients[0]
        .query_one(
            "SELECT COUNT(*) FROM messages WHERE to_user_id = $1 AND NOT is_read",
            &[&reader],
        )
        .await
        .unwrap()
        .get(0)
}
