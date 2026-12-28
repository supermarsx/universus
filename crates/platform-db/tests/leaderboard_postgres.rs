//! Rankings against PostgreSQL: who is where, and why.

mod fleet_support;

use std::time::Instant;

use fleet_support::World;
use game_leaderboard::{Board, ScoreCategory};
use game_universe::{LocalizedText, UniverseState};
use platform_db::{
    CachedRanking, Database, GameplayQueueInput, RankingPage, RankingQuery, UniverseActor,
    UniverseChange, UniverseCreateInput,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

fn query(universe_id: i64, board: Board, viewer: Option<i32>) -> RankingQuery {
    RankingQuery {
        universe_id,
        board,
        category: ScoreCategory::Total,
        page: Some(1),
        page_size: 50,
        viewer,
    }
}

async fn page(database: &Database, universe_id: i64, board: Board) -> RankingPage {
    database
        .ranking_page(&query(universe_id, board, None))
        .await
        .unwrap()
}

fn ids(page: &RankingPage) -> Vec<i32> {
    page.entries.iter().map(|entry| entry.id).collect()
}

/// `count` players of one universe; the higher the number, the better.
async fn seed(client: &Client, universe_id: i64, prefix: &str, count: i32) {
    client
        .batch_execute(&format!(
            "INSERT INTO users (username, email, password_hash, universe_id)
             SELECT '{prefix}_' || i, '{prefix}_' || i || '@example.test', 'x', {universe_id}
             FROM generate_series(1, {count}) AS i;
             INSERT INTO player_scores (user_id, total_score, economy_score, research_score,
                                        military_score)
             SELECT id, 3 * n, n, n, n
             FROM (SELECT id, substr(username, length('{prefix}') + 2)::BIGINT AS n FROM users
                   WHERE universe_id = {universe_id} AND username LIKE '{prefix}%') AS player
             ON CONFLICT (user_id) DO UPDATE SET total_score = EXCLUDED.total_score,
                 economy_score = EXCLUDED.economy_score, research_score = EXCLUDED.research_score,
                 military_score = EXCLUDED.military_score;"
        ))
        .await
        .unwrap();
}

async fn id_of(client: &Client, name: &str) -> i32 {
    client
        .query_one("SELECT id FROM users WHERE username = $1", &[&name])
        .await
        .unwrap()
        .get(0)
}

/// RNK-001, RNK-002: a finished building changes score and rank.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_completed_building_changes_score_and_rank() {
    let world = World::create().await;
    let database = &world.database;
    let me = &world.defender;
    let before = database.player_standing(me.user_id).await.unwrap().unwrap();
    assert_eq!((before.scores.total, before.ranks[0]), (0, Some(2)));
    database
        .gameplay_enqueue_building(&GameplayQueueInput {
            user_id: me.id.clone(),
            planet_id: me.planet_id.to_string(),
            item_type: "metal_mine".to_string(),
            target_level: Some(1),
            quantity: None,
            metal_cost: 4_000,
            crystal_cost: 1_500,
            deuterium_cost: 0,
            energy_required: 0,
            duration_seconds: 0,
        })
        .await
        .unwrap();
    database.process_due_gameplay_queues(10).await.unwrap();
    let after = database.player_standing(me.user_id).await.unwrap().unwrap();
    assert_eq!((after.scores.total, after.scores.economy), (5, 5));
    assert_eq!(after.ranks[0], Some(1));
    assert_eq!(after.ranks[1], Some(1));
    let board = page(database, world.universe_id, Board::Players).await;
    assert_eq!(
        ids(&board),
        [me.user_id, world.attacker.user_id, world.outsider.user_id],
        "equal scores: who was there first"
    );
    assert_eq!(board.entries[0].name, "Settler");
}

/// RNK-010: play for a while, then count everything again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recount_gives_the_same_scores() {
    let world = World::create().await;
    let database = &world.database;
    let me = &world.attacker;
    // Units and levels that were never built have no points; start with none.
    world
        .stock(
            me.planet_id,
            "shipyard = 12, research_lab = 12, small_cargo = 0",
        )
        .await;
    world
        .research(me, "astrophysics = 3, espionage_technology = 5")
        .await;
    let order = |item: &str, level: Option<i32>, quantity: Option<i64>, cost: [i64; 3]| {
        GameplayQueueInput {
            user_id: me.id.clone(),
            planet_id: me.planet_id.to_string(),
            item_type: item.to_string(),
            target_level: level,
            quantity,
            metal_cost: cost[0],
            crystal_cost: cost[1],
            deuterium_cost: cost[2],
            energy_required: 0,
            duration_seconds: 0,
        }
    };
    world
        .client
        .batch_execute("UPDATE planets SET metal = 9000000, crystal = 9000000")
        .await
        .unwrap();
    database
        .gameplay_enqueue_building(&order("metal_mine", Some(1), None, [60, 15, 0]))
        .await
        .unwrap();
    database.process_due_gameplay_queues(10).await.unwrap();
    database
        .gameplay_enqueue_research(&order("energy_technology", Some(1), None, [0, 800, 400]))
        .await
        .unwrap();
    database.process_due_gameplay_queues(10).await.unwrap();
    for (unit, count) in [("light_fighter", 7), ("colony_ship", 1), ("small_cargo", 5)] {
        let spec = game_economy::Unit::parse(unit).unwrap().spec();
        let cost = spec.cost.times(count).unwrap();
        database
            .gameplay_enqueue_ships(&order(
                unit,
                None,
                Some(count),
                [cost.metal, cost.crystal, cost.deuterium],
            ))
            .await
            .unwrap();
        database.process_due_gameplay_queues(10).await.unwrap();
    }
    assert_eq!(
        database.recount_scores(None).await.unwrap().differences,
        [],
        "after building"
    );
    let scores = database
        .player_standing(me.user_id)
        .await
        .unwrap()
        .unwrap()
        .scores;
    assert!(scores.economy == 0 && scores.research == 1 && scores.military > 60);

    // On the way, lost in battle, and used up by a new colony.
    let mut colony = world.mission(
        "colony",
        "colonize",
        "empty_coordinate",
        &[("colony_ship", 1)],
    );
    colony.target_position = 9;
    world.launch(colony).await.unwrap();
    world
        .launch(world.mission("raid", "attack", "planet", &[("light_fighter", 7)]))
        .await
        .unwrap();
    world
        .launch(world.mission("cargo", "transport", "planet", &[("small_cargo", 2)]))
        .await
        .unwrap();
    assert_eq!(database.recount_scores(None).await.unwrap().differences, []);
    world
        .stock(world.defender.planet_id, "rocket_launcher = 0")
        .await;
    for _ in 0..3 {
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
        assert_eq!(
            database.recount_scores(None).await.unwrap().differences,
            [],
            "while fleets fly and fight"
        );
    }

    // The nightly check finds a score that is wrong, once a day, and leaves it.
    world
        .client
        .execute(
            "UPDATE player_scores SET economy_score = economy_score + 2 WHERE user_id = $1",
            &[&me.user_id],
        )
        .await
        .unwrap();
    let check = database.check_scores().await.unwrap().unwrap();
    assert_eq!(check.players, 3);
    assert_eq!(check.differences.len(), 1);
    assert_eq!(check.differences[0].category, "economy");
    assert_eq!(
        check.differences[0].stored - check.differences[0].recounted,
        2_000
    );
    assert_eq!(database.check_scores().await.unwrap(), None);
    assert_eq!(database.score_checks().await.unwrap()[0].differences, 1);
    assert_eq!(
        database
            .latest_score_differences(world.universe_id)
            .await
            .unwrap(),
        check.differences
    );
}

/// RNK-004.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alliance_has_the_sum_of_its_members() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    seed(&client, 1, "p", 5).await;
    client
        .batch_execute(
            "INSERT INTO alliances (name, tag, founder_id)
             SELECT 'Two', 'TWO', id FROM users WHERE username = 'p_1'
             UNION ALL SELECT 'One', 'ONE', id FROM users WHERE username = 'p_5';
             INSERT INTO alliance_members (alliance_id, user_id)
             SELECT alliances.id, users.id FROM alliances, users
             WHERE (tag = 'TWO' AND username IN ('p_1', 'p_2', 'p_4'))
                OR (tag = 'ONE' AND username = 'p_5');",
        )
        .await
        .unwrap();
    let viewer = id_of(&client, "p_5").await;
    let board = database
        .ranking_page(&query(1, Board::Alliances, Some(viewer)))
        .await
        .unwrap();
    let seen: Vec<_> = board
        .entries
        .iter()
        .map(|entry| (entry.name.as_str(), entry.scores.total, entry.members))
        .collect();
    assert_eq!(seen, [("Two", 21, Some(3)), ("One", 15, Some(1))]);
    assert_eq!(board.own_rank, Some(2));

    client
        .batch_execute(
            "UPDATE player_scores SET total_score = total_score + 10
             WHERE user_id = (SELECT id FROM users WHERE username = 'p_5')",
        )
        .await
        .unwrap();
    let board = page(&database, 1, Board::Alliances).await;
    assert_eq!(board.entries[0].name, "One");
    client
        .batch_execute(
            "DELETE FROM alliance_members
             WHERE user_id = (SELECT id FROM users WHERE username = 'p_4')",
        )
        .await
        .unwrap();
    let board = page(&database, 1, Board::Alliances).await;
    assert_eq!(board.entries[1].scores.total, 9);
}

/// RNK-008: who is left out, who stays, and that nobody sees another's name
/// after an erasure.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn banned_erased_and_vacationing_players_are_shown_as_decided() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    seed(&client, 1, "p", 10).await;
    client
        .batch_execute(
            "UPDATE users SET vacation_mode = TRUE WHERE username = 'p_10';
             INSERT INTO account_suspensions (user_id, reason, expires_at)
             SELECT id, 'for a day', now() + INTERVAL '1 day' FROM users WHERE username = 'p_9';
             INSERT INTO account_suspensions (user_id, reason)
             SELECT id, 'for good' FROM users WHERE username = 'p_8';
             ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent;
             UPDATE users SET privacy_erased_at = now(), username = 'erased-7'
             WHERE username = 'p_7';
             UPDATE users SET privacy_erasure_pending = TRUE WHERE username = 'p_6';
             INSERT INTO generated_bots (universe_id, user_id, bot_name, bot_personality,
                                         skill_level, galaxy, system, position)
             SELECT 1, id, 'Bot', 'calm', 'easy', 1, 1, 1 FROM users WHERE username = 'p_5';
             UPDATE users SET deleted_at = now() WHERE username = 'p_3';",
        )
        .await
        .unwrap();
    db.grant_staff_role(id_of(&client, "p_4").await, "superadmin")
        .await;
    let board = page(&database, 1, Board::Players).await;
    let names: Vec<_> = board
        .entries
        .iter()
        .map(|entry| (entry.rank, entry.name.as_str(), entry.on_vacation))
        .collect();
    assert_eq!(
        names,
        [
            (1, "p_10", true),
            (2, "p_9", false),
            (3, "p_2", false),
            (4, "p_1", false)
        ]
    );
    assert_eq!(board.total, 4);

    // A profile says no more than that the account is not there.
    let viewer = id_of(&client, "p_1").await;
    for (name, visible) in [
        ("p_10", true),
        ("p_8", true),
        ("erased-7", false),
        ("p_6", false),
        ("p_3", false),
    ] {
        let profile = database
            .player_profile(1, id_of(&client, name).await, viewer)
            .await
            .unwrap();
        assert_eq!(profile.is_some(), visible, "{name}");
    }
    let banned = database
        .player_profile(1, id_of(&client, "p_8").await, viewer)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(banned.standing.ranks, [None; 4]);
    assert_eq!(
        database.player_profile(2, viewer, viewer).await,
        Ok(None),
        "another universe"
    );
}

/// RNK-005 and RNK-007.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pages_own_place_and_daily_history() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    seed(&client, 1, "p", 120).await;
    let viewer = id_of(&client, "p_20").await;
    let mut own = query(1, Board::Players, Some(viewer));
    own.page = None;
    let board = database.ranking_page(&own).await.unwrap();
    assert_eq!(
        (board.page, board.own_rank, board.total),
        (3, Some(101), 120)
    );
    assert_eq!(board.entries[0].rank, 101);
    assert_eq!(board.entries.len(), 20);
    own.page = Some(i64::MAX);
    assert_eq!(database.ranking_page(&own).await.unwrap().entries, []);

    assert_eq!(database.take_ranking_snapshot().await.unwrap(), 120);
    assert_eq!(
        database.take_ranking_snapshot().await.unwrap(),
        0,
        "once a day"
    );
    assert_eq!(
        page(&database, 1, Board::Players).await.entries[0].previous_rank,
        None,
        "today is not the past"
    );
    client
        .batch_execute(
            "UPDATE player_ranking_history SET taken_on = taken_on - 1;
             INSERT INTO player_ranking_history SELECT user_id, taken_on - 300, total_score,
                 economy_score, research_score, military_score, total_rank, economy_rank,
                 research_rank, military_rank FROM player_ranking_history;
             UPDATE player_scores SET total_score = 9999 WHERE user_id =
                 (SELECT id FROM users WHERE username = 'p_20')",
        )
        .await
        .unwrap();
    let first = page(&database, 1, Board::Players).await.entries.remove(0);
    assert_eq!((first.id, first.previous_rank), (viewer, Some(101)));
    assert_eq!(database.take_ranking_snapshot().await.unwrap(), 120);
    let history = database
        .ranking_history(Board::Players, viewer)
        .await
        .unwrap();
    assert_eq!(
        history.iter().map(|day| day.ranks[0]).collect::<Vec<_>>(),
        [Some(101), Some(1)],
        "older than six months is gone"
    );
}

/// The account page counts the players of the own universe only, and nobody who
/// is not ranked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rank_of_an_account_is_that_of_its_universe() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let other: i64 = client
        .query_one(
            "INSERT INTO universes (name, speed, registration_open) VALUES ('Far', 1, TRUE)
             RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    seed(&client, 1, "near", 3).await;
    seed(&client, other, "far", 9).await;
    let rank = |name: &'static str| {
        let (database, client) = (&database, &client);
        async move {
            let id = id_of(client, name).await.to_string();
            let meta = database.gameplay_profile_meta_for_user(&id).await.unwrap();
            meta.unwrap().rank
        }
    };
    assert_eq!(rank("near_3").await, Some(1));
    assert_eq!(rank("near_1").await, Some(3));
    assert_eq!(rank("far_3").await, Some(7));
    let boss = id_of(&client, "near_3").await;
    db.grant_staff_role(boss, "superadmin").await;
    assert_eq!(rank("near_3").await, None, "staff are not ranked");
    assert_eq!(rank("near_1").await, Some(2));
}

#[tokio::test]
async fn playing_staff_are_visible_but_ineligible_for_season_rewards() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let far: i64 = client.query_one(
        "INSERT INTO universes (name, speed, registration_open) VALUES ('Far', 1, TRUE) RETURNING id",
        &[],
    ).await.unwrap().get(0);
    seed(&client, 1, "near", 7).await;
    seed(&client, far, "far", 1).await;
    let player = id_of(&client, "near_1").await;
    let admin = id_of(&client, "near_2").await;
    let vacant = id_of(&client, "near_3").await;
    let other = id_of(&client, "far_1").await;
    db.grant_staff_role(admin, "superadmin").await;
    db.grant_staff_role(vacant, "superadmin").await;
    client.batch_execute(
        "INSERT INTO planets (user_id,universe_id,name,galaxy,system,position)
         SELECT id,universe_id,'Home',1,21,substr(username,length(username))::INTEGER
         FROM users WHERE username IN ('near_1','near_2','near_4','near_5','near_6','near_7','far_1');
         INSERT INTO planets (user_id,universe_id,name,galaxy,system,position)
         SELECT id,universe_id,'Colony',1,21,8 FROM users WHERE username = 'near_2';
         UPDATE users SET vacation_mode = TRUE WHERE username = 'near_1';
         UPDATE users SET deleted_at = now() WHERE username = 'near_4';
         UPDATE users SET privacy_erasure_pending = TRUE WHERE username = 'near_5';
         INSERT INTO account_suspensions (user_id, reason)
             SELECT id, 'permanent' FROM users WHERE username = 'near_6';
         INSERT INTO generated_bots (universe_id, user_id, bot_name, bot_personality,
                                     skill_level, galaxy, system, position)
             SELECT 1, id, 'Bot', 'calm', 'easy', 1, 21, 7 FROM users WHERE username = 'near_7';
         UPDATE player_scores SET research_score = 4, total_score = 6
             WHERE user_id = (SELECT id FROM users WHERE username = 'near_1');"
    ).await.unwrap();
    let position = |user: i32, category| {
        let database = &database;
        async move {
            database
                .personal_ranking(&user.to_string(), category)
                .await
                .unwrap()
        }
    };
    use ScoreCategory::{Research, Total};
    assert_eq!(
        position(admin, Total).await,
        Some((1, 2)),
        "first to reach the tied score"
    );
    assert_eq!(position(player, Total).await, Some((2, 2)));
    assert_eq!(position(admin, Research).await, Some((2, 2)));
    assert_eq!(position(other, Total).await, Some((1, 1)));
    assert_eq!(position(vacant, Total).await, None);
    for name in ["near_4", "near_5", "near_6", "near_7"] {
        assert_eq!(position(id_of(&client, name).await, Total).await, None);
    }
    let public = database
        .ranking_page(&query(1, Board::Players, Some(admin)))
        .await
        .unwrap();
    assert_eq!(public.own_rank, Some(1));
    assert_eq!(ids(&public), [admin, player]);
    client
        .execute(
            "UPDATE users SET leaderboard_hidden = TRUE WHERE id = $1",
            &[&admin],
        )
        .await
        .unwrap();
    assert_eq!(position(admin, Total).await, None);
    assert_eq!(position(player, Total).await, Some((1, 1)));
    assert_eq!(position(other, Total).await, Some((1, 1)));
    for category in ScoreCategory::ALL {
        let mut request = query(1, Board::Players, Some(admin));
        request.category = category;
        let board = database.ranking_page(&request).await.unwrap();
        assert_eq!(board.own_rank, None);
        assert_eq!(ids(&board), [player]);
    }
    client
        .execute(
            "UPDATE users SET leaderboard_hidden = FALSE WHERE id = $1",
            &[&admin],
        )
        .await
        .unwrap();
    assert_eq!(position(player, Total).await, Some((2, 2)));
    assert!(client
        .query_opt("SELECT 1 FROM ranked_accounts WHERE user_id=$1", &[&admin])
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        database
            .player_standing(admin)
            .await
            .unwrap()
            .unwrap()
            .ranks[0],
        Some(1)
    );
    client
        .execute("DELETE FROM player_scores WHERE user_id = $1", &[&admin])
        .await
        .unwrap();
    assert_eq!(
        position(admin, Total).await,
        Some((2, 2)),
        "missing score still gets a position"
    );
    assert_eq!(position(player, Total).await, Some((1, 2)));
}

/// A cached order is used only while it is the order: every change of a score
/// or of who is ranked is noticed, also one that was open when it was read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cached_order_is_never_served_out_of_date() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    seed(&client, 1, "p", 5).await;
    let ask = query(1, Board::Players, None);
    let cached = || async {
        let order = database
            .ranking_order(1, Board::Players, ScoreCategory::Total)
            .await
            .unwrap();
        CachedRanking {
            snapshot: order.snapshot,
            total: order.ids.len() as i64,
            own_rank: None,
            page: 1,
            ids: order.ids,
        }
    };
    let first = cached().await;
    assert_eq!(
        database
            .ranking_page_from_cache(&ask, &first)
            .await
            .unwrap(),
        Some(database.ranking_page(&ask).await.unwrap())
    );
    let hidden = first.ids[0];
    client
        .execute(
            "UPDATE users SET leaderboard_hidden = TRUE WHERE id = $1",
            &[&hidden],
        )
        .await
        .unwrap();
    assert!(database
        .ranking_page_from_cache(&ask, &first)
        .await
        .unwrap()
        .is_none());
    let visible = cached().await;
    assert_eq!(visible.ids, first.ids[1..]);
    client
        .execute(
            "UPDATE users SET leaderboard_hidden = FALSE WHERE id = $1",
            &[&hidden],
        )
        .await
        .unwrap();
    assert!(database
        .ranking_page_from_cache(&ask, &visible)
        .await
        .unwrap()
        .is_none());
    let first = cached().await;
    assert_eq!(first.ids[0], hidden);
    // A new name is not a new order, and is shown at once.
    client
        .batch_execute("UPDATE users SET username = 'renamed' WHERE username = 'p_5'")
        .await
        .unwrap();
    let renamed = database
        .ranking_page_from_cache(&ask, &first)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(renamed.entries[0].name, "renamed");

    let mut slow = db.client().await;
    let open = slow.transaction().await.unwrap();
    open.batch_execute(
        "UPDATE player_scores SET total_score = 500
         WHERE user_id = (SELECT id FROM users WHERE username = 'p_1')",
    )
    .await
    .unwrap();
    let during = cached().await;
    assert!(database
        .ranking_page_from_cache(&ask, &during)
        .await
        .unwrap()
        .is_some());
    open.commit().await.unwrap();
    assert_eq!(
        database
            .ranking_page_from_cache(&ask, &during)
            .await
            .unwrap(),
        None
    );

    for change in [
        "INSERT INTO account_suspensions (user_id, reason)
         SELECT id, 'x' FROM users WHERE username = 'p_2'",
        "UPDATE users SET privacy_erasure_pending = TRUE WHERE username = 'p_3'",
        "INSERT INTO alliances (name, tag, founder_id)
         SELECT 'A', 'AAA', id FROM users WHERE username = 'p_4';
         INSERT INTO alliance_members (alliance_id, user_id)
         SELECT alliances.id, founder_id FROM alliances",
        "DELETE FROM player_scores WHERE user_id =
             (SELECT id FROM users WHERE username = 'p_4')",
    ] {
        let before = cached().await;
        assert!(database
            .ranking_page_from_cache(&ask, &before)
            .await
            .unwrap()
            .is_some());
        client.batch_execute(change).await.unwrap();
        assert_eq!(
            database
                .ranking_page_from_cache(&ask, &before)
                .await
                .unwrap(),
            None,
            "{change}"
        );
    }
}

/// UNI: a merge carries scores, history, achievements, events and seasons.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_universe_merge_joins_the_rankings() {
    const ADMIN: UniverseActor = UniverseActor {
        user_id: 7,
        universe_id: Some(1),
    };
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let mut universes = Vec::new();
    for name in ["Source", "Target"] {
        let created = database
            .create_universe(
                UniverseCreateInput {
                    name: name.to_string(),
                    speed: 1,
                    registration_open: true,
                    seed: Some(1),
                },
                ADMIN,
            )
            .await
            .unwrap();
        universes.push(created.id);
    }
    let (source, target) = (universes[0], universes[1]);
    seed(&client, source, "s", 3).await;
    seed(&client, target, "t", 4).await;
    let s3 = id_of(&client, "s_3").await;
    client
        .batch_execute(&format!(
            "SELECT note_game_event({s3}, 'battles_won', 'battle:1');
             INSERT INTO ladders (code, name, description, universe_id, start_time, end_time)
             VALUES ('m', 'M', '', {source}, now() AT TIME ZONE 'UTC' - INTERVAL '1 day',
                     now() AT TIME ZONE 'UTC' + INTERVAL '1 day')"
        ))
        .await
        .unwrap();
    for id in [source, target] {
        for next in [UniverseState::Online, UniverseState::Maintenance] {
            database
                .change_universe(
                    id,
                    UniverseChange::State {
                        next,
                        notice: LocalizedText::new(),
                    },
                    ADMIN,
                )
                .await
                .unwrap();
        }
    }
    database.process_achievements().await.unwrap();
    database.take_ranking_snapshot().await.unwrap();
    client
        .batch_execute("UPDATE player_ranking_history SET taken_on = taken_on - 1")
        .await
        .unwrap();
    client
        .batch_execute(&format!(
            "SELECT note_game_event({s3}, 'battles_won', 'battle:2')"
        ))
        .await
        .unwrap();
    let cached = database
        .ranking_order(target, Board::Players, ScoreCategory::Total)
        .await
        .unwrap();
    let plan = database.plan_universe_merge(source, target).await.unwrap();
    database
        .merge_universes(source, target, &plan.digest, ADMIN)
        .await
        .unwrap();

    let board = page(&database, target, Board::Players).await;
    assert_eq!(board.total, 7);
    assert_eq!(
        board
            .entries
            .iter()
            .map(|entry| entry.scores.total)
            .collect::<Vec<_>>(),
        [12, 9, 9, 6, 6, 3, 3]
    );
    assert_eq!(page(&database, source, Board::Players).await.total, 0);
    let mine = board.entries.iter().find(|entry| entry.id == s3).unwrap();
    assert_eq!(mine.previous_rank, Some(1));
    let stale = CachedRanking {
        snapshot: cached.snapshot,
        total: 4,
        own_rank: None,
        page: 1,
        ids: cached.ids,
    };
    assert_eq!(
        database
            .ranking_page_from_cache(&query(target, Board::Players, None), &stale)
            .await
            .unwrap(),
        None
    );
    database.process_achievements().await.unwrap();
    let row = client
        .query_one(
            "SELECT (SELECT value FROM player_statistics
                     WHERE user_id = $1 AND stat = 'battles_won') AS battles,
                    (SELECT COUNT(*) FROM user_achievements WHERE user_id = $1) AS earned,
                    (SELECT universe_id FROM ladders) AS season_in",
            &[&s3],
        )
        .await
        .unwrap();
    assert_eq!(
        (
            row.get::<_, i64>("battles"),
            row.get::<_, i64>("earned"),
            row.get::<_, i64>("season_in")
        ),
        (2, 1, target)
    );
    database.advance_seasons().await.unwrap();
}

/// Ten thousand players. The limit is generous, for a busy machine and a debug
/// build; the times are printed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ten_thousand_players_are_ranked_quickly() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    seed(&client, 1, "p", 10_000).await;
    client.batch_execute("ANALYZE").await.unwrap();
    let viewer = id_of(&client, "p_5000").await;
    let mut ask = query(1, Board::Players, Some(viewer));
    ask.page = None;
    let mut times = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        let board = database.ranking_page(&ask).await.unwrap();
        times.push(start.elapsed());
        assert_eq!((board.total, board.own_rank), (10_000, Some(5_001)));
    }
    times.sort();
    let order = database
        .ranking_order(1, Board::Players, ScoreCategory::Total)
        .await
        .unwrap();
    let cached = CachedRanking {
        snapshot: order.snapshot,
        total: 10_000,
        own_rank: Some(5_001),
        page: 101,
        ids: order.ids[5_000..5_050].to_vec(),
    };
    let mut from_cache = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        assert!(database
            .ranking_page_from_cache(&ask, &cached)
            .await
            .unwrap()
            .is_some());
        from_cache.push(start.elapsed());
    }
    from_cache.sort();
    let start = Instant::now();
    database.player_standing(viewer).await.unwrap().unwrap();
    let standing = start.elapsed();
    let start = Instant::now();
    database.take_ranking_snapshot().await.unwrap();
    println!(
        "10,000 players: page median {:?}, slowest {:?}; from a cached order median {:?}; \
         own standing {standing:?}; daily snapshot {:?}",
        times[10],
        times[19],
        from_cache[10],
        start.elapsed()
    );
    assert!(times[10].as_millis() < 500, "{:?}", times[10]);
}
