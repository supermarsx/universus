//! Achievements, badges and their rewards (ACH-001 to ACH-014).
//!
//! Triggers of step 161 write a `player_events` row in the transaction of each
//! fact. [`Database::process_achievements`] adds new events to the statistics of
//! a player, unlocks what they reach, and pays for it, in one transaction under
//! the lock of that player's account. Two workers therefore never handle the
//! same player at once, and what is unlocked or paid is recorded under a key
//! that exists once.

mod check_in;
mod prizes;
mod seasons;
pub(crate) mod timed;

pub use prizes::*;
pub use seasons::*;

use std::time::{Duration, Instant};

use game_achievements::{check_shown_badges, shown_progress, SECRET_NAME};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_postgres::{Row, Transaction};

use crate::admin::is_own_price;
use crate::leaderboard::achievement_population;
use crate::{
    end_modifier, notify, post_dark_matter, start_modifier, Database, DbResult, ModifierEffect,
    ModifierScope, NotificationInput,
};

// Computer players may earn ordinary gameplay milestones. An explicit list
// keeps seasons, competitions, purchases and new categories out by default.
// The same test applies to fresh events and to progress accumulated earlier.
const BOT_MILESTONE: &str = "entry.stat IN (
    'fleets_sent','colonies_founded','moons_gained','expeditions_completed',
    'long_expeditions','espionage_successes','metal_produced','crystal_produced',
    'deuterium_produced','highest_building_level','highest_research_level',
    'units_built','trades_completed','battles_won','defences_won',
    'alliances_joined','alliance_wars_won')
    AND NOT EXISTS (SELECT 1 FROM badges WHERE id=entry.badge_id AND matrix_shop_badge(code))";

// A bot that earned anything under the event rules keeps it even after a
// pause or opt-out. Recheck under lock before reversing any legacy awards.
const LEGACY_BOT: &str = "users.is_bot AND users.privacy_erased_at IS NULL
    AND NOT EXISTS (SELECT 1 FROM bots WHERE user_id = users.id AND capabilities @> jsonb_build_object('badges',true))
    AND NOT EXISTS (SELECT 1 FROM user_achievements WHERE user_id = users.id AND granted_by = 'bot_events')";

/// Players per look for work, and how long one run looks for more.
const PLAYERS_AT_ONCE: i64 = 200;
const RUN_TIME: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadgeRow {
    pub id: i32,
    pub code: String,
    pub name: String,
    pub description: String,
    pub earned_at_unix: Option<i64>,
    pub public: bool,
    pub visibility: Option<String>,
    /// 1 to 3 for badges the player chose by hand.
    pub display_slot: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AchievementReward {
    DarkMatter(i32),
    /// Raises `effect`, a key of `gameplay_modifiers`, by `percent`.
    Booster {
        effect: String,
        percent: i32,
        hours: i32,
    },
}

/// An entry of the catalogue, for one player if there is one. Of a secret one
/// that is not earned, nothing but the id is filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchievementRow {
    pub id: i32,
    /// Also the key of its translation (ACH-013).
    pub code: Option<String>,
    pub name: String,
    pub description: String,
    pub translations: serde_json::Value,
    pub art: Option<String>,
    pub category: Option<String>,
    pub tier: Option<String>,
    pub points: Option<i32>,
    pub is_secret: bool,
    pub is_active: bool,
    pub statistic: Option<String>,
    pub threshold: Option<i64>,
    pub progress: Option<i64>,
    /// Universe unlocks and eligible players, withheld for hidden or unscoped entries.
    pub completion: Option<(i64, i64)>,
    pub badge_code: Option<String>,
    pub reward: Option<AchievementReward>,
    pub unlocked_at_unix: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BadgeChoice {
    Saved,
    /// More than three, or one twice.
    Invalid,
    /// One of them is not the player's.
    NotEarned,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AchievementRun {
    /// Players that were looked at.
    pub players: u64,
    pub unlocked: u64,
    /// Rolled back whole; the next run tries again.
    pub failed: u64,
}

/// Which entries to read, and whether for the eyes of staff.
#[derive(Clone, Copy)]
enum Reader {
    Anyone,
    Player(i32),
    Staff,
    /// Everything there is, with what this player has.
    StaffFor(i32),
}

/// Everything that staff can give to one player, and since when they have it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerGifts {
    pub achievements: Vec<AchievementRow>,
    pub badges: Vec<BadgeRow>,
    pub rewards: Vec<RewardRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewardRow {
    pub id: i32,
    /// That of the achievement it was made for.
    pub code: String,
    pub name: String,
    pub reward: AchievementReward,
    pub is_given: bool,
}

impl Database {
    /// What everybody may know of the catalogue.
    pub async fn achievement_catalogue(&self) -> DbResult<Vec<AchievementRow>> {
        self.read_achievements(Reader::Anyone).await
    }

    /// Everything, with secrets and entries that are switched off.
    pub async fn achievement_catalogue_for_staff(&self) -> DbResult<Vec<AchievementRow>> {
        self.read_achievements(Reader::Staff).await
    }

    pub async fn achievements_of(&self, user_id: i32) -> DbResult<Vec<AchievementRow>> {
        self.read_achievements(Reader::Player(user_id)).await
    }

    async fn read_achievements(&self, reader: Reader) -> DbResult<Vec<AchievementRow>> {
        let (user_id, staff) = match reader {
            Reader::Anyone => (None, false),
            Reader::Player(user_id) => (Some(user_id), false),
            Reader::Staff => (None, true),
            Reader::StaffFor(user_id) => (Some(user_id), true),
        };
        let client = self.pool.get().await.map_err(text)?;
        let population = achievement_population();
        let rows = client
            .query(
                &format!(
                    "WITH eligible AS MATERIALIZED (
                     SELECT player.id
                     FROM users AS viewer
                     JOIN users AS player ON player.universe_id = viewer.universe_id
                     WHERE viewer.id = $1 AND NOT $2 AND {population}
                 ), completions AS (
                     SELECT earned.achievement_id, COUNT(*) AS completed_players
                     FROM eligible
                     JOIN user_achievements AS earned ON earned.user_id = eligible.id
                     WHERE $1::INTEGER IS NOT NULL AND NOT $2 AND earned.unlocked_at IS NOT NULL
                     GROUP BY earned.achievement_id
                 )
                 SELECT entry.id, entry.code, entry.name, entry.description, entry.category,
                        entry.translations, entry.art,
                        (SELECT COUNT(*) FROM eligible) AS eligible_players,
                        COALESCE(completions.completed_players, 0) AS completed_players,
                        entry.tier, COALESCE(mine.points, achievement_points_for(
                            entry.points, (SELECT achievement_points_multiplier($1)))) AS points,
                        entry.is_secret, entry.is_active, entry.stat, entry.threshold,
                        COALESCE(done.value, 0) AS value, badges.code AS badge_code,
                        rewards.reward_type, rewards.value AS reward_value, rewards.effect,
                        rewards.duration_hours,
                        EXTRACT(EPOCH FROM mine.unlocked_at)::BIGINT AS unlocked_at
                 FROM achievements AS entry
                 LEFT JOIN completions ON completions.achievement_id = entry.id
                 LEFT JOIN badges ON badges.id = entry.badge_id
                 LEFT JOIN rewards ON rewards.id = entry.reward_id
                 LEFT JOIN user_achievements AS mine
                     ON mine.achievement_id = entry.id AND mine.user_id = $1
                     AND mine.unlocked_at IS NOT NULL
                 LEFT JOIN player_statistics AS done
                     ON done.user_id = $1 AND done.stat = entry.stat
                 WHERE $2 OR entry.is_active OR mine.unlocked_at IS NOT NULL
                 ORDER BY entry.sort_order, entry.id"
                ),
                &[&user_id, &staff],
            )
            .await
            .map_err(text)?;
        Ok(rows
            .iter()
            .map(|row| achievement_row(row, user_id.is_some(), staff))
            .collect())
    }

    /// Every badge there is, with those of the player marked.
    pub async fn badges_of(&self, user_id: Option<i32>) -> DbResult<Vec<BadgeRow>> {
        self.read_badges(user_id, false).await
    }

    /// What staff can choose from when they give something to this player.
    pub async fn gifts_for(&self, user_id: i32) -> DbResult<PlayerGifts> {
        let achievements = self.read_achievements(Reader::StaffFor(user_id)).await?;
        let badges = self.read_badges(Some(user_id), true).await?;
        let client = self.pool.get().await.map_err(text)?;
        let rewards = client
            .query(
                "SELECT id, code, name, reward_type, value AS reward_value, effect,
                        duration_hours,
                        EXISTS (SELECT 1 FROM user_rewards AS mine
                                WHERE mine.reward_id = rewards.id AND mine.user_id = $1) AS is_given
                 FROM rewards ORDER BY id",
                &[&user_id],
            )
            .await
            .map_err(text)?;
        Ok(PlayerGifts {
            achievements,
            badges,
            // One that pays nothing is no gift.
            rewards: rewards
                .iter()
                .filter_map(|row| {
                    Some(RewardRow {
                        id: row.get("id"),
                        code: row.get("code"),
                        name: row.get("name"),
                        reward: reward_of(row)?,
                        is_given: row.get("is_given"),
                    })
                })
                .collect(),
        })
    }

    async fn read_badges(&self, user_id: Option<i32>, staff: bool) -> DbResult<Vec<BadgeRow>> {
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                // The badge of a secret achievement would give it away.
                "SELECT badges.id, badges.code, badges.name, badges.description,
                        EXTRACT(EPOCH FROM mine.earned_at)::BIGINT AS earned_at,
                        mine.display_slot, badge_is_public(badges.id) AS public_badge,
                        (SELECT badge_visibility FROM users WHERE id=$1) AS badge_visibility
                 FROM badges
                 LEFT JOIN user_badges AS mine ON mine.badge_id = badges.id AND mine.user_id = $1
                 WHERE ($2 OR mine.user_id IS NOT NULL OR badge_is_public(badges.id))
                   AND (NOT $2 OR NOT matrix_shop_badge(badges.code))
                 ORDER BY badges.id",
                &[&user_id, &staff],
            )
            .await
            .map_err(text)?;
        Ok(rows.iter().map(badge_row).collect())
    }

    /// Choose the badges on the profile, in this order (ACH-007).
    pub async fn show_badges(&self, user_id: i32, badges: &[i32]) -> DbResult<BadgeChoice> {
        let mode = if badges.is_empty() {
            "none"
        } else {
            "selected"
        };
        self.set_badge_visibility(user_id, mode, badges).await
    }

    pub async fn set_badge_visibility(
        &self,
        user_id: i32,
        visibility: &str,
        badges: &[i32],
    ) -> DbResult<BadgeChoice> {
        if !matches!(visibility, "auto" | "none" | "selected")
            || (visibility == "selected") == badges.is_empty()
            || check_shown_badges(badges).is_err()
        {
            return Ok(BadgeChoice::Invalid);
        }
        let mut client = self.pool.get().await.map_err(text)?;
        let transaction = client.transaction().await.map_err(text)?;
        // Serialize the mode and the slots. An invalid selection rolls back both.
        if transaction
            .execute(
                "UPDATE users SET badge_visibility=$2 WHERE id=$1 AND privacy_erased_at IS NULL",
                &[&user_id, &visibility],
            )
            .await
            .map_err(text)?
            != 1
        {
            return Ok(BadgeChoice::Invalid);
        }
        transaction
            .execute(
                "UPDATE user_badges SET display_slot = NULL
                 WHERE user_id = $1 AND display_slot IS NOT NULL",
                &[&user_id],
            )
            .await
            .map_err(text)?;
        let shown = transaction
            .execute(
                "UPDATE user_badges SET display_slot = chosen.slot::SMALLINT
                 FROM unnest($2::INTEGER[]) WITH ORDINALITY AS chosen (badge_id, slot)
                 WHERE user_badges.user_id = $1 AND user_badges.badge_id = chosen.badge_id
                   AND badge_is_public(chosen.badge_id)",
                &[&user_id, &badges],
            )
            .await
            .map_err(text)?;
        if shown != badges.len() as u64 {
            return Ok(BadgeChoice::NotEarned);
        }
        transaction.commit().await.map_err(text)?;
        Ok(BadgeChoice::Saved)
    }

    /// Handle new events, oldest first. Safe to run in any number of workers.
    pub async fn process_achievements(&self) -> DbResult<AchievementRun> {
        self.take_back_from_bots().await?;
        self.process_players(
            "SELECT user_id FROM (
                 SELECT user_id, MIN(id) AS oldest FROM player_events
                 WHERE processed_at IS NULL AND user_id <> ALL ($1)
                 GROUP BY user_id
                 UNION ALL
                 SELECT b.user_id, NULL::BIGINT FROM bots b
                 JOIN users u ON u.id = b.user_id
                 WHERE b.achievement_recheck AND b.state = 'active'
                   AND NOT COALESCE(u.is_locked,false) AND b.user_id <> ALL ($1)
                   AND bot_society_enabled(b.user_id,'badges')
             ) pending GROUP BY user_id ORDER BY MIN(oldest) NULLS LAST, user_id LIMIT $2",
        )
        .await
    }

    /// Unlock entries that players reached before the entry existed or was
    /// switched on (ACH-014). Looks at all statistics, so it runs less often.
    pub async fn process_past_achievements(&self) -> DbResult<AchievementRun> {
        self.process_players(&format!(
            "SELECT DISTINCT done.user_id
             FROM achievements AS entry
             JOIN player_statistics AS done
                 ON done.stat = entry.stat AND done.value >= entry.threshold
             JOIN users ON users.id = done.user_id
                 AND (NOT users.is_bot OR (NOT COALESCE(users.is_locked,false)
                     AND bot_society_enabled(users.id,'badges') AND {BOT_MILESTONE}))
             WHERE entry.is_active AND done.user_id <> ALL ($1) AND NOT EXISTS (
                 SELECT 1 FROM user_achievements AS mine
                 WHERE mine.user_id = done.user_id AND mine.achievement_id = entry.id
                   AND mine.unlocked_at IS NOT NULL)
             ORDER BY done.user_id LIMIT $2"
        ))
        .await
    }

    /// Reconcile awards left by versions before BOT-011 only.
    async fn take_back_from_bots(&self) -> DbResult<()> {
        let mut client = self.pool.get().await.map_err(text)?;
        let bots = client
            .query(
                &format!(
                    "SELECT id FROM users WHERE {LEGACY_BOT} AND (
                     EXISTS (SELECT 1 FROM user_achievements WHERE user_id = users.id)
                     OR EXISTS (SELECT 1 FROM user_badges WHERE user_id = users.id AND NOT from_cosmetic)
                     OR EXISTS (SELECT 1 FROM user_rewards WHERE user_id = users.id))
                 ORDER BY id LIMIT $1"
                ),
                &[&PLAYERS_AT_ONCE],
            )
            .await
            .map_err(text)?;
        for bot in bots {
            take_back(&mut client, bot.get("id")).await?;
        }
        Ok(())
    }

    /// `next` finds players, except those in `$1`, at most `$2`.
    async fn process_players(&self, next: &str) -> DbResult<AchievementRun> {
        let start = Instant::now();
        let mut client = self.pool.get().await.map_err(text)?;
        let mut run = AchievementRun::default();
        let mut tried = Vec::<i32>::new();
        loop {
            let players = client
                .query(next, &[&tried, &PLAYERS_AT_ONCE])
                .await
                .map_err(text)?;
            if players.is_empty() {
                return Ok(run);
            }
            for row in players {
                let user_id: i32 = row.get("user_id");
                tried.push(user_id);
                run.players += 1;
                match process_player(&mut client, user_id).await {
                    Ok(unlocked) => run.unlocked += unlocked,
                    Err(error) => {
                        run.failed += 1;
                        tracing::error!(user_id, %error, "achievements were not processed");
                    }
                }
                if start.elapsed() > RUN_TIME {
                    return Ok(run);
                }
            }
        }
    }

    /// Give an achievement, with its badge, reward and notice. For services only:
    /// staff give through [`Database::staff_change`]. Returns `None` without such
    /// an achievement or player, and `false` if it was already earned.
    pub async fn grant_achievement(
        &self,
        user_id: i32,
        achievement_id: i32,
        granted_by: &str,
    ) -> DbResult<Option<bool>> {
        let mut client = self.pool.get().await.map_err(text)?;
        let transaction = client.transaction().await.map_err(text)?;
        let given = give_achievement(&transaction, user_id, achievement_id, granted_by).await?;
        transaction.commit().await.map_err(text)?;
        Ok(given)
    }

    /// `None` without such a badge or player, `false` if the player has it.
    pub async fn grant_badge(&self, user_id: i32, badge_id: i32) -> DbResult<Option<bool>> {
        let mut client = self.pool.get().await.map_err(text)?;
        let transaction = client.transaction().await.map_err(text)?;
        let given = give_badge(&transaction, user_id, badge_id).await?;
        transaction.commit().await.map_err(text)?;
        Ok(given)
    }

    /// `None` without such a reward or player, `false` if it was paid before.
    pub async fn grant_reward(&self, user_id: i32, reward_id: i32) -> DbResult<Option<bool>> {
        let mut client = self.pool.get().await.map_err(text)?;
        let transaction = client.transaction().await.map_err(text)?;
        let given = give_reward(&transaction, user_id, reward_id).await?;
        transaction.commit().await.map_err(text)?;
        Ok(given)
    }

    /// The rewards a player got: code, amount and time.
    pub async fn rewards_of(&self, user_id: i32) -> DbResult<Vec<(i32, String, Option<i32>, i64)>> {
        let client = self.pool.get().await.map_err(text)?;
        let rows = client
            .query(
                "SELECT rewards.id, rewards.name, paid.amount,
                        EXTRACT(EPOCH FROM paid.granted_at)::BIGINT AS granted_at
                 FROM user_rewards AS paid JOIN rewards ON rewards.id = paid.reward_id
                 WHERE paid.user_id = $1 ORDER BY paid.granted_at, rewards.id",
                &[&user_id],
            )
            .await
            .map_err(text)?;
        Ok(rows
            .iter()
            .map(|row| {
                (
                    row.get("id"),
                    row.get("name"),
                    row.get("amount"),
                    row.get("granted_at"),
                )
            })
            .collect())
    }

    /// Events that have been counted for longer than the retention period.
    pub async fn delete_old_player_events(&self) -> DbResult<u64> {
        let client = self.pool.get().await.map_err(text)?;
        client
            .execute(
                "DELETE FROM player_events WHERE processed_at < now() - INTERVAL '6 months'",
                &[],
            )
            .await
            .map_err(text)
    }
}

/// Everything that achievements gave to one bot. The Dark Matter goes back entry
/// by entry, and a running booster ends now.
async fn take_back(client: &mut deadpool_postgres::Client, user_id: i32) -> DbResult<()> {
    let transaction = client.transaction().await.map_err(text)?;
    let Some(account) = transaction
        .query_opt(
            &format!(
                "SELECT universe_id FROM users WHERE id=$1 AND {LEGACY_BOT}
                      FOR NO KEY UPDATE OF users SKIP LOCKED"
            ),
            &[&user_id],
        )
        .await
        .map_err(text)?
    else {
        // Busy: the next run finds it again.
        return Ok(());
    };
    for statement in [
        "DELETE FROM user_achievements WHERE user_id = $1",
        "DELETE FROM user_badges WHERE user_id = $1 AND NOT from_cosmetic",
        "DELETE FROM user_rewards WHERE user_id = $1",
    ] {
        transaction
            .execute(statement, &[&user_id])
            .await
            .map_err(text)?;
    }
    let paid = transaction
        .query(
            "SELECT amount, reference FROM dark_matter_ledger
             WHERE user_id = $1 AND kind = 'achievement' AND reference IS NOT NULL ORDER BY id",
            &[&user_id],
        )
        .await
        .map_err(text)?;
    for entry in paid {
        // An entry that was taken back before is not taken again.
        post_dark_matter(
            &transaction,
            account.get("universe_id"),
            user_id,
            -i64::from(entry.get::<_, i32>("amount")),
            "achievement_taken_back",
            entry.get("reference"),
        )
        .await?;
    }
    let boosters = transaction
        .query(
            "SELECT id FROM gameplay_modifiers
             WHERE user_id = $1 AND source LIKE 'achievement:%' ORDER BY id",
            &[&user_id],
        )
        .await
        .map_err(text)?;
    for booster in boosters {
        end_modifier(&transaction, booster.get("id"))
            .await
            .map_err(|error| format!("{error:?}"))?;
    }
    transaction.commit().await.map_err(text)
}

/// A player's new events. Ineligible bots still accumulate statistics.
async fn process_player(client: &mut deadpool_postgres::Client, user_id: i32) -> DbResult<u64> {
    let transaction = client.transaction().await.map_err(text)?;
    let account = transaction
        .query_opt(
            "SELECT universe_id, is_bot, privacy_erased_at IS NOT NULL AS erased,
                    (NOT is_bot OR (NOT COALESCE(is_locked,false)
                       AND bot_society_enabled(id,'badges'))) AS may_earn
             FROM users WHERE id = $1 FOR NO KEY UPDATE SKIP LOCKED",
            &[&user_id],
        )
        .await
        .map_err(text)?;
    let erased = match &account {
        Some(account) => account.get("erased"),
        // Either busy, for example in another worker, or deleted.
        None => transaction
            .query_opt("SELECT id FROM users WHERE id = $1", &[&user_id])
            .await
            .map_err(text)?
            .is_none(),
    };
    if erased {
        for table in ["player_events", "player_statistics"] {
            transaction
                .execute(
                    &format!("DELETE FROM {table} WHERE user_id = $1"),
                    &[&user_id],
                )
                .await
                .map_err(text)?;
        }
        transaction.commit().await.map_err(text)?;
        return Ok(0);
    }
    let Some(account) = account else {
        return Ok(0);
    };
    let universe_id: i64 = account.get("universe_id");
    transaction
        .execute(
            "WITH taken AS (
                 UPDATE player_events SET processed_at = now()
                 WHERE user_id = $1 AND processed_at IS NULL
                 RETURNING stat, amount
             )
             INSERT INTO player_statistics AS known (user_id, stat, value)
             SELECT $1, stat,
                    LEAST(CASE WHEN stat LIKE 'highest\\_%' THEN MAX(amount) ELSE SUM(amount) END,
                          9000000000000000000)::BIGINT
             FROM taken GROUP BY stat
             ON CONFLICT (user_id, stat) DO UPDATE SET
                 value = CASE WHEN known.stat LIKE 'highest\\_%'
                              THEN GREATEST(known.value, EXCLUDED.value)
                              ELSE LEAST(known.value::NUMERIC + EXCLUDED.value,
                                         9000000000000000000)::BIGINT END,
                 updated_at = now()",
            &[&user_id],
        )
        .await
        .map_err(text)?;
    // One planet writes one of these every ten minutes. Their source names a
    // moment, so none comes back.
    transaction
        .execute(
            "DELETE FROM player_events WHERE user_id = $1 AND processed_at = now()
             AND stat IN ('metal_produced', 'crystal_produced', 'deuterium_produced')",
            &[&user_id],
        )
        .await
        .map_err(text)?;
    if !account.get::<_, bool>("may_earn") {
        transaction.commit().await.map_err(text)?;
        return Ok(0);
    }
    // An ordinary event, a retroactive scan or an explicit recheck can all
    // settle the same bot. Clear the marker only in the award transaction.
    // A bot being configured may be locked; let the next tick retry then.
    if account.get::<_, bool>("is_bot") {
        let recheck = transaction
            .execute(
                "UPDATE bots SET achievement_recheck=false
             WHERE user_id IN (SELECT user_id FROM bots WHERE user_id=$1
               AND achievement_recheck FOR UPDATE SKIP LOCKED)",
                &[&user_id],
            )
            .await
            .map_err(text)?;
        if recheck != 0 {
            transaction.execute(
                &format!("INSERT INTO user_badges (user_id,badge_id,earned_at)
                 SELECT mine.user_id, entry.badge_id, mine.unlocked_at
                 FROM user_achievements mine JOIN achievements entry ON entry.id=mine.achievement_id
                 WHERE mine.user_id=$1 AND mine.unlocked_at IS NOT NULL AND mine.granted_by='bot_events'
                   AND entry.badge_id IS NOT NULL AND entry.is_active AND {BOT_MILESTONE}
                 ON CONFLICT DO NOTHING"), &[&user_id]
            ).await.map_err(text)?;
        }
    }
    let mut earned = transaction
        .query(
            &format!("INSERT INTO user_achievements
                 (user_id, achievement_id, progress, points, granted_by, unlocked_at)
             SELECT $1, entry.id, entry.threshold,
                    achievement_points_for(entry.points, (SELECT achievement_points_multiplier($1))),
                    CASE WHEN $2 THEN 'bot_events' ELSE 'events' END, now()
             FROM achievements AS entry
             JOIN player_statistics AS done
                 ON done.user_id = $1 AND done.stat = entry.stat AND done.value >= entry.threshold
             WHERE entry.is_active AND (NOT $2 OR ({BOT_MILESTONE}))
             ON CONFLICT (user_id, achievement_id) DO UPDATE
                 SET progress = EXCLUDED.progress, points = EXCLUDED.points,
                     granted_by = EXCLUDED.granted_by, unlocked_at = EXCLUDED.unlocked_at
                 WHERE user_achievements.unlocked_at IS NULL
             RETURNING achievement_id"),
            &[&user_id, &account.get::<_, bool>("is_bot")],
        )
        .await
        .map_err(text)?
        .iter()
        .map(|row| row.get::<_, i32>("achievement_id"))
        .collect::<Vec<_>>();
    earned.sort_unstable();
    for achievement_id in &earned {
        hand_over(&transaction, universe_id, user_id, *achievement_id).await?;
    }
    transaction.commit().await.map_err(text)?;
    Ok(earned.len() as u64)
}

/// The universe of an account that can earn something, locked until the
/// transaction ends. `None` if it does not exist, is erased or is a bot.
async fn lock_account(transaction: &Transaction<'_>, user_id: i32) -> DbResult<Option<i64>> {
    transaction
        .query_opt(
            "SELECT universe_id FROM users
             WHERE id = $1 AND privacy_erased_at IS NULL AND NOT is_bot FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await
        .map(|row| row.map(|row| row.get("universe_id")))
        .map_err(text)
}

pub(crate) async fn give_achievement(
    transaction: &crate::cached::Transaction<'_>,
    user_id: i32,
    achievement_id: i32,
    granted_by: &str,
) -> DbResult<Option<bool>> {
    let Some(universe_id) = lock_account(transaction, user_id).await? else {
        return Ok(None);
    };
    let known = transaction
        .query_opt(
            "SELECT id FROM achievements WHERE id = $1",
            &[&achievement_id],
        )
        .await
        .map_err(text)?;
    if known.is_none() {
        return Ok(None);
    }
    let earned = transaction
        .query_opt(
            "INSERT INTO user_achievements
                 (user_id, achievement_id, progress, points, granted_by, unlocked_at)
             SELECT $1, id, COALESCE(threshold, 1),
                    achievement_points_for(points, (SELECT achievement_points_multiplier($1))), $3, now()
             FROM achievements WHERE id = $2
             ON CONFLICT (user_id, achievement_id) DO UPDATE
                 SET progress = EXCLUDED.progress, points = EXCLUDED.points,
                     granted_by = EXCLUDED.granted_by, unlocked_at = EXCLUDED.unlocked_at
                 WHERE user_achievements.unlocked_at IS NULL
             RETURNING achievement_id",
            &[&user_id, &achievement_id, &granted_by],
        )
        .await
        .map_err(text)?;
    if earned.is_some() {
        hand_over(transaction, universe_id, user_id, achievement_id).await?;
    }
    Ok(Some(earned.is_some()))
}

pub(crate) async fn give_badge(
    transaction: &Transaction<'_>,
    user_id: i32,
    badge_id: i32,
) -> DbResult<Option<bool>> {
    if lock_account(transaction, user_id).await?.is_none() {
        return Ok(None);
    }
    // Paid profile badges must use the reviewed shop grant, including its Matrix gate.
    let known = transaction
        .query_opt(
            "SELECT id FROM badges WHERE id = $1 AND NOT matrix_shop_badge(code)",
            &[&badge_id],
        )
        .await
        .map_err(text)?;
    if known.is_none() {
        return Ok(None);
    }
    add_badge(transaction, user_id, badge_id).await.map(Some)
}

pub(crate) async fn give_reward(
    transaction: &crate::cached::Transaction<'_>,
    user_id: i32,
    reward_id: i32,
) -> DbResult<Option<bool>> {
    let Some(universe_id) = lock_account(transaction, user_id).await? else {
        return Ok(None);
    };
    let Some(reward) = transaction
        .query_opt(
            "SELECT id AS reward_id, code, reward_type, value AS reward_value, effect,
                    duration_hours FROM rewards WHERE id = $1",
            &[&reward_id],
        )
        .await
        .map_err(text)?
    else {
        return Ok(None);
    };
    pay_reward(transaction, universe_id, user_id, &reward)
        .await
        .map(Some)
}

/// Badge, reward and notice of an achievement that was just stored as earned.
async fn hand_over(
    transaction: &crate::cached::Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    achievement_id: i32,
) -> DbResult<()> {
    let entry = transaction
        .query_one(
            "SELECT entry.code, entry.name, earned.points, entry.tier, entry.badge_id,
                    (SELECT jsonb_object_agg(key, value -> 'name')
                       FROM jsonb_each(entry.translations) WHERE value ? 'name') AS names,
                    badges.code AS badge_code, rewards.id AS reward_id, rewards.reward_type,
                    rewards.value AS reward_value, rewards.effect, rewards.duration_hours
             FROM achievements AS entry
             JOIN user_achievements AS earned ON earned.achievement_id = entry.id AND earned.user_id = $2
             LEFT JOIN badges ON badges.id = entry.badge_id
             LEFT JOIN rewards ON rewards.id = entry.reward_id
             WHERE entry.id = $1",
            &[&achievement_id, &user_id],
        )
        .await
        .map_err(text)?;
    if let Some(badge_id) = entry.get("badge_id") {
        add_badge(transaction, user_id, badge_id).await?;
    }
    // Whoever set the reward gets the achievement without it (ACT-023).
    let is_own = is_own_price(
        &**transaction,
        user_id,
        "achievement",
        &achievement_id.to_string(),
    )
    .await
    .map_err(text)?;
    if entry.get::<_, Option<i32>>("reward_id").is_some() && !is_own {
        pay_reward(transaction, universe_id, user_id, &entry).await?;
    }
    let reward = reward_of(&entry).filter(|_| !is_own);
    notify(
        transaction,
        &NotificationInput {
            reference: Some(("achievement", achievement_id)),
            metadata: Some(json!({
                "event": "achievement_unlocked",
                "achievementId": achievement_id,
                "code": entry.get::<_, String>("code"),
                "name": entry.get::<_, String>("name"),
                "names": entry.get::<_, Option<serde_json::Value>>("names"),
                "tier": entry.get::<_, Option<String>>("tier"),
                "points": entry.get::<_, i32>("points"),
                "badge": entry.get::<_, Option<String>>("badge_code"),
                "darkMatter": match &reward {
                    Some(AchievementReward::DarkMatter(amount)) => Some(*amount),
                    _ => None,
                },
                "booster": match &reward {
                    Some(AchievementReward::Booster { effect, percent, hours }) => Some(json!({
                        "effect": effect, "percent": percent, "hours": hours
                    })),
                    _ => None,
                },
            })),
            ..NotificationInput::of(user_id, "achievement_unlocked")
        },
    )
    .await
    .map(|_| ())
    .map_err(text)
}

async fn add_badge(transaction: &Transaction<'_>, user_id: i32, badge_id: i32) -> DbResult<bool> {
    transaction
        .execute(
            "INSERT INTO user_badges (user_id, badge_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            &[&user_id, &badge_id],
        )
        .await
        .map(|added| added == 1)
        .map_err(text)
}

/// Pays a reward unless the player has it. The caller holds the account.
async fn pay_reward(
    transaction: &crate::cached::Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    row: &Row,
) -> DbResult<bool> {
    let recorded = transaction
        .execute(
            "INSERT INTO user_rewards (user_id, reward_id, amount) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
            &[
                &user_id,
                &row.get::<_, i32>("reward_id"),
                &row.get::<_, Option<i32>>("reward_value"),
            ],
        )
        .await
        .map_err(text)?;
    if recorded == 0 {
        return Ok(false);
    }
    let code: String = row.get("code");
    match reward_of(row) {
        Some(AchievementReward::DarkMatter(amount)) => {
            post_dark_matter(
                transaction,
                universe_id,
                user_id,
                i64::from(amount),
                "achievement",
                &format!("achievement:{code}"),
            )
            .await?;
        }
        Some(AchievementReward::Booster {
            effect,
            percent,
            hours,
        }) => {
            let effect = ModifierEffect::ALL
                .into_iter()
                .find(|known| known.key() == effect)
                .ok_or_else(|| format!("reward {code} has an unknown effect"))?;
            start_modifier(
                transaction,
                ModifierScope::Player(user_id),
                effect,
                f64::from(percent),
                &format!("achievement:{code}"),
                Some(i64::from(hours) * 3_600),
            )
            .await
            .map_err(|error| format!("{error:?}"))?;
        }
        None => {}
    }
    Ok(true)
}

/// From the columns `reward_type`, `reward_value`, `effect`, `duration_hours`.
pub(crate) fn reward_of(row: &Row) -> Option<AchievementReward> {
    let value: Option<i32> = row.get("reward_value");
    match row.get::<_, Option<String>>("reward_type")?.as_str() {
        "dark_matter" => value
            .filter(|amount| *amount > 0)
            .map(AchievementReward::DarkMatter),
        "booster" => Some(AchievementReward::Booster {
            effect: row.get::<_, Option<String>>("effect")?,
            percent: value?,
            hours: row.get::<_, Option<i32>>("duration_hours")?,
        }),
        _ => None,
    }
}

fn achievement_row(row: &Row, for_player: bool, for_staff: bool) -> AchievementRow {
    let unlocked_at_unix: Option<i64> = row.get("unlocked_at");
    let is_secret: bool = row.get("is_secret");
    if is_secret && unlocked_at_unix.is_none() && !for_staff {
        return AchievementRow {
            id: row.get("id"),
            code: None,
            name: SECRET_NAME.to_string(),
            description: String::new(),
            translations: json!({}),
            art: None,
            category: None,
            tier: None,
            points: None,
            is_secret,
            is_active: true,
            statistic: None,
            threshold: None,
            progress: None,
            completion: None,
            badge_code: None,
            reward: None,
            unlocked_at_unix: None,
        };
    }
    let threshold: Option<i64> = row.get("threshold");
    AchievementRow {
        id: row.get("id"),
        code: row.get("code"),
        name: row.get("name"),
        description: row.get("description"),
        translations: row.get("translations"),
        art: row.get("art"),
        category: row.get("category"),
        tier: row.get("tier"),
        points: row.get("points"),
        is_secret,
        is_active: row.get("is_active"),
        statistic: row.get("stat"),
        threshold,
        completion: (for_player && !for_staff)
            .then(|| (row.get("completed_players"), row.get("eligible_players"))),
        progress: threshold.filter(|_| for_player).map(|threshold| {
            if unlocked_at_unix.is_some() {
                threshold
            } else {
                shown_progress(row.get("value"), threshold)
            }
        }),
        badge_code: row.get("badge_code"),
        reward: reward_of(row),
        unlocked_at_unix,
    }
}

pub(crate) fn badge_row(row: &Row) -> BadgeRow {
    BadgeRow {
        id: row.get("id"),
        code: row.get("code"),
        name: row.get("name"),
        description: row.get("description"),
        earned_at_unix: row.get("earned_at"),
        display_slot: row.get("display_slot"),
        public: row.get("public_badge"),
        visibility: row.get("badge_visibility"),
    }
}

/// With what the server said, which the error alone leaves out.
fn text(error: impl std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        text = format!("{text}: {error}");
        cause = error.source();
    }
    text
}
