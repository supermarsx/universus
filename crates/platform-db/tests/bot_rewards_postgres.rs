//! Bots earn ordinary gameplay rewards by default, unless explicitly disabled.

mod bot_support;

use bot_support::Yard;

/// Enough for many entries of the catalogue, among them one that pays Dark
/// Matter.
async fn deeds(yard: &Yard, user_id: i32) {
    yard.run(&format!(
        "INSERT INTO player_events (user_id, stat, source, amount)
         SELECT {user_id}, stat, 'test', MAX(threshold) FROM achievements
         WHERE stat IS NOT NULL AND threshold IS NOT NULL GROUP BY stat
         ON CONFLICT (user_id, stat, source) DO NOTHING"
    ))
    .await;
}

/// Achievements, badges, rewards and running boosters from achievements.
async fn earned(yard: &Yard, user_id: i32) -> [i64; 4] {
    let count = |table: &str, more: &str| {
        yard.number_of(format!(
            "SELECT COUNT(*) FROM {table} WHERE user_id = {user_id} {more}"
        ))
    };
    [
        count("user_achievements", "AND unlocked_at IS NOT NULL").await,
        count("user_badges", "").await,
        count("user_rewards", "").await,
        count(
            "gameplay_modifiers",
            "AND source LIKE 'achievement:%' AND (ends_at IS NULL OR ends_at > now())",
        )
        .await,
    ]
}

async fn dark_matter(yard: &Yard, user_id: i32) -> i64 {
    yard.number_of(format!(
        "SELECT dark_matter::BIGINT FROM users WHERE id = {user_id}"
    ))
    .await
}

async fn ledger_is_right(yard: &Yard) -> bool {
    yard.number(
        "SELECT COUNT(*) FROM users WHERE dark_matter <> COALESCE(
            (SELECT SUM(amount) FROM dark_matter_ledger WHERE user_id = users.id), 0)",
    )
    .await
        == 0
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opted_out_bot_earns_nothing_and_a_person_everything() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    yard.run("UPDATE bots SET capabilities=jsonb_build_object('badges',false)")
        .await;
    let person = yard.person("Person").await.id;
    let before = (
        dark_matter(&yard, bot).await,
        dark_matter(&yard, person).await,
    );
    deeds(&yard, bot).await;
    deeds(&yard, person).await;
    yard.database.process_achievements().await.unwrap();
    yard.database.process_past_achievements().await.unwrap();

    assert_eq!(earned(&yard, bot).await, [0; 4]);
    assert_eq!(dark_matter(&yard, bot).await, before.0);
    assert!(earned(&yard, person).await[0] > 20);
    assert!(dark_matter(&yard, person).await > before.1);

    // The statistics of a bot go on, and its events are done with.
    assert!(
        yard.number_of(format!(
            "SELECT COUNT(*) FROM player_statistics WHERE user_id = {bot}"
        ))
        .await
            > 5
    );
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM player_events WHERE processed_at IS NULL")
            .await,
        0
    );

    // Nor by hand.
    let achievement = yard
        .number("SELECT MIN(id)::BIGINT FROM achievements")
        .await as i32;
    let badge = yard.number("SELECT MIN(id)::BIGINT FROM badges").await as i32;
    let reward = yard.number("SELECT MIN(id)::BIGINT FROM rewards").await as i32;
    let database = &yard.database;
    assert_eq!(
        database.grant_achievement(bot, achievement, "staff").await,
        Ok(None)
    );
    assert_eq!(database.grant_badge(bot, badge).await, Ok(None));
    assert_eq!(database.grant_reward(bot, reward).await, Ok(None));
    assert_eq!(earned(&yard, bot).await, [0; 4]);
}

/// What bots earned before the rule goes back, once, through the ledger.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_upgrade_takes_back_what_bots_have() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    yard.run("UPDATE bots SET capabilities=jsonb_build_object('badges',false)")
        .await;
    let person = yard.person("Person").await.id;
    let before = dark_matter(&yard, bot).await;
    // As it was: the bot was treated like the person.
    deeds(&yard, person).await;
    yard.database.process_achievements().await.unwrap();
    yard.run(&format!(
        "INSERT INTO user_achievements (user_id, achievement_id, progress, points, granted_by, unlocked_at)
         SELECT {bot}, achievement_id, progress, points, granted_by, unlocked_at
         FROM user_achievements WHERE user_id = {person};
         INSERT INTO user_badges (user_id, badge_id)
         SELECT {bot}, badge_id FROM user_badges WHERE user_id = {person};
         INSERT INTO user_rewards (user_id, reward_id, amount)
         SELECT {bot}, reward_id, amount FROM user_rewards WHERE user_id = {person};
         DO $$ DECLARE paid RECORD; BEGIN
             FOR paid IN SELECT amount, reference FROM dark_matter_ledger
                         WHERE user_id = {person} AND kind = 'achievement' ORDER BY id LOOP
                 INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind, reference)
                 VALUES (1, {bot}, paid.amount, 0, 'achievement', paid.reference);
             END LOOP;
         END $$;"
    ))
    .await;
    let kept = (
        earned(&yard, person).await,
        dark_matter(&yard, person).await,
    );
    let paid = dark_matter(&yard, bot).await - before;
    assert!(paid > 0);
    assert!(earned(&yard, bot).await[0] > 20);

    // The scheduler may run twice at once, and will run again.
    for _ in 0..2 {
        let (one, two) = tokio::join!(
            yard.database.process_achievements(),
            yard.database.process_achievements()
        );
        one.unwrap();
        two.unwrap();
    }
    assert_eq!(earned(&yard, bot).await, [0; 4]);
    assert_eq!(dark_matter(&yard, bot).await, before);
    assert!(ledger_is_right(&yard).await);
    assert_eq!(
        yard.number_of(format!(
            "SELECT -SUM(amount)::BIGINT FROM dark_matter_ledger
             WHERE user_id = {bot} AND kind = 'achievement_taken_back'"
        ))
        .await,
        paid
    );
    assert_eq!(
        (
            earned(&yard, person).await,
            dark_matter(&yard, person).await
        ),
        kept
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn achievement_rewards_require_active_opt_in_and_survive_pause_and_reenable() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
    let db = &yard.database;
    let before = dark_matter(&yard, bot).await;
    yard.run("UPDATE bots SET capabilities=jsonb_build_object('badges',true);
              UPDATE universes SET bots_paused=true WHERE id=1;
              UPDATE achievements SET is_active=code IN ('first_fleet','season_podium','career_scholar_2','scholar')").await;
    deeds(&yard, bot).await;
    assert_eq!(db.process_achievements().await.unwrap().failed, 0);
    assert_eq!(db.process_past_achievements().await.unwrap().unlocked, 0);
    assert_eq!(earned(&yard, bot).await, [0; 4]);
    yard.run("UPDATE universes SET bots_paused=false WHERE id=1")
        .await;
    let (a, b) = tokio::join!(
        db.process_past_achievements(),
        db.process_past_achievements()
    );
    assert_eq!(a.unwrap().failed + b.unwrap().failed, 0);
    assert_eq!(earned(&yard, bot).await, [3, 2, 3, 1]);
    let paid = dark_matter(&yard, bot).await;
    assert_eq!(paid - before, 800);
    let id = yard
        .number("SELECT id::BIGINT FROM achievements WHERE code='season_podium'")
        .await as i32;
    assert_eq!(db.grant_achievement(bot, id, "staff").await, Ok(None));
    assert_eq!(
        yard.number_of(format!(
            "SELECT COUNT(*) FROM user_achievements WHERE user_id={bot}
              AND achievement_id={id}"
        ))
        .await,
        0
    );
    for enabled in [false, true] {
        yard.run(&format!(
            "UPDATE bots SET capabilities=jsonb_build_object('badges',{enabled})"
        ))
        .await;
        assert_eq!(db.process_achievements().await.unwrap().failed, 0);
        assert_eq!(db.process_past_achievements().await.unwrap().unlocked, 0);
        assert_eq!(earned(&yard, bot).await, [3, 2, 3, 1]);
        assert_eq!(dark_matter(&yard, bot).await, paid);
    }
    assert_eq!(
        yard.number_of(format!(
            "SELECT COUNT(*) FROM dark_matter_ledger WHERE user_id={bot}
                       AND kind='achievement_taken_back'"
        ))
        .await,
        0
    );
    // A new event uses the very same award path. Existing awards remain
    // untouched when it crosses a new threshold.
    yard.run(&format!(
        "UPDATE achievements SET is_active=true WHERE code='foundations';
         INSERT INTO player_events (user_id,stat,source,amount)
         VALUES ({bot},'highest_building_level','fresh',5)"
    ))
    .await;
    assert_eq!(db.process_achievements().await.unwrap().unlocked, 1);
    assert_eq!(dark_matter(&yard, bot).await, paid + 100);
    assert_eq!(db.process_achievements().await.unwrap().unlocked, 0);
    assert_eq!(dark_matter(&yard, bot).await, paid + 100);
    assert!(ledger_is_right(&yard).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bot_defaults_recheck_old_statistics_once_and_respect_opt_outs() {
    let yard = Yard::create().await;
    let db = &yard.database;
    let bots = yard.bots(3, None, 5).await;
    let (old, opted_out, fresh) = (bots[0], bots[1], bots[2]);
    assert_eq!(yard.number("SELECT COUNT(*) FROM bots WHERE bot_society_enabled(user_id,'badges') AND bot_society_enabled(user_id,'avatar')").await,3);
    let migration = include_str!("../../../database/sql/steps/447_bot_achievements.sql");
    // Simulate pre-447 rows with one missing setting and one deliberate refusal.
    // Experience comes from real queue completion triggers, not starter levels.
    yard.run(&format!(r#"
        DROP TRIGGER bot_profile_defaults ON bots;
        UPDATE bots SET capabilities='{{"avatar":false,"spy":false}}' WHERE user_id={old};
        UPDATE bots SET capabilities='{{"badges":false}}' WHERE user_id={opted_out};
        UPDATE achievements SET is_active=code IN ('architect','first_fleet');
        INSERT INTO construction_queue (planet_id,building_type,level,end_time,metal_cost,
            crystal_cost,deuterium_cost,status)
        SELECT id,'metal_mine',15,now(),0,0,0,'processing' FROM planets WHERE user_id IN ({old},{opted_out});
        UPDATE construction_queue SET status='completed' WHERE status='processing';
    "#)).await;
    assert_eq!(db.process_achievements().await.unwrap().unlocked, 0);
    assert_eq!(yard.number_of(format!("SELECT value FROM player_statistics WHERE user_id={old} AND stat='highest_building_level'")).await,15);
    let before = dark_matter(&yard, old).await;
    yard.run(migration).await;
    assert_eq!(
        yard.number_of(format!(
            "SELECT COUNT(*) FROM bots WHERE user_id={old}
        AND bot_society_enabled(user_id,'badges') AND NOT bot_society_enabled(user_id,'avatar')
        AND capabilities->>'spy'='false'"
        ))
        .await,
        1
    );
    yard.run("UPDATE universes SET bots_paused=true WHERE id=1")
        .await;
    assert_eq!(db.process_achievements().await.unwrap().unlocked, 0);
    yard.run("UPDATE universes SET bots_paused=false WHERE id=1")
        .await;
    let (a, b) = tokio::join!(db.process_achievements(), db.process_achievements());
    assert_eq!(a.unwrap().unlocked + b.unwrap().unlocked, 1);
    assert_eq!(earned(&yard, old).await, [1, 1, 1, 0]);
    assert_eq!(dark_matter(&yard, old).await, before + 300);
    assert_eq!(earned(&yard, opted_out).await, [0; 4]);
    assert_eq!(
        yard.number("SELECT COUNT(*) FROM bots WHERE achievement_recheck")
            .await,
        0
    );

    // Repair a missing badge without replaying the reward or inflating progress.
    yard.run(&format!("DELETE FROM user_badges WHERE user_id={old}"))
        .await;
    yard.run(migration).await;
    assert_eq!(db.process_achievements().await.unwrap().unlocked, 0);
    assert_eq!(earned(&yard, old).await, [1, 1, 1, 0]);
    assert_eq!(dark_matter(&yard, old).await, before + 300);
    assert_eq!(earned(&yard, opted_out).await, [0; 4]);
    yard.run(&format!(
        "SELECT note_game_event({fresh},'fleets_sent','test:launch');
        UPDATE bots SET capabilities=jsonb_build_object('badges',true) WHERE user_id={opted_out}"
    ))
    .await;
    assert_eq!(db.process_achievements().await.unwrap().unlocked, 2);
    assert_eq!(earned(&yard, fresh).await, [1, 1, 1, 0]);
    assert_eq!(earned(&yard, opted_out).await, [1, 1, 1, 0]);
    assert_eq!(db.process_past_achievements().await.unwrap().unlocked, 0);
    assert!(ledger_is_right(&yard).await);
}
