//! Computer players earn no achievements, badges or rewards (BOT-011).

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
async fn a_bot_earns_nothing_and_a_person_everything() {
    let yard = Yard::create().await;
    let bot = yard.bots(1, None, 5).await[0];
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
