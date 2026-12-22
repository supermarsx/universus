//! What staff change: entries of the catalogue and seasons (ACH-008, ACH-011).
//! Nothing here touches what players have earned.

use game_achievements::{MAX_DARK_MATTER, MAX_POINTS};
use game_leaderboard::{season_rewards_are_valid, ScoreCategory, SeasonBasis, SeasonReward};
use platform_auth::Permission;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio_postgres::types::Json;
use tokio_postgres::Row;

use super::{reward_of, AchievementReward};
use crate::{
    Database, ModifierEffect, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffTarget,
};

const MAX_SEASON_SECONDS: i64 = 366 * 86_400;
/// How far in the past a start may be: the time it takes to send the form.
const LATE_START_SECONDS: i64 = 300;

/// Fields that are `None` keep their value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AchievementChange {
    pub is_active: Option<bool>,
    pub points: Option<i32>,
    /// `Some(None)` takes the reward away.
    pub reward: Option<Option<AchievementReward>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonInput {
    /// Chosen by the caller, so that a repeated request creates one season.
    pub command_id: String,
    pub universe_id: i64,
    pub name: String,
    pub description: String,
    pub category: ScoreCategory,
    pub basis: SeasonBasis,
    pub rewards: Vec<SeasonReward>,
    pub starts_at_unix: i64,
    pub ends_at_unix: i64,
}

impl Database {
    pub async fn change_achievement(
        &self,
        actor: &StaffActor,
        achievement_id: i32,
        change: &AchievementChange,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.staff_connection().await?;
        let action = begin(
            &mut client,
            actor,
            "achievement.change",
            StaffTarget::platform("achievement", achievement_id),
            reason,
        )
        .await?;
        if let Err(refusal) = check_change(change) {
            return Err(action.refuse(refusal).await);
        }
        let read = "SELECT entry.code, entry.name, entry.points, entry.is_active,
                           rewards.reward_type, rewards.value AS reward_value, rewards.effect,
                           rewards.duration_hours
                    FROM achievements AS entry
                    LEFT JOIN rewards ON rewards.id = entry.reward_id
                    WHERE entry.id = $1 FOR UPDATE OF entry";
        let transaction = action.transaction();
        let Some(before) = transaction.query_opt(read, &[&achievement_id]).await? else {
            return Err(action.refuse(StaffError::NotFound).await);
        };
        transaction
            .execute(
                "UPDATE achievements SET is_active = COALESCE($2, is_active),
                        points = COALESCE($3, points) WHERE id = $1",
                &[&achievement_id, &change.is_active, &change.points],
            )
            .await?;
        match &change.reward {
            None => {}
            Some(None) => {
                transaction
                    .execute(
                        "UPDATE achievements SET reward_id = NULL WHERE id = $1",
                        &[&achievement_id],
                    )
                    .await?;
            }
            Some(Some(reward)) => {
                let (kind, value, effect, hours) = match reward {
                    AchievementReward::DarkMatter(amount) => ("dark_matter", amount, None, None),
                    AchievementReward::Booster {
                        effect,
                        percent,
                        hours,
                    } => ("booster", percent, Some(effect), Some(hours)),
                };
                let name = match reward {
                    AchievementReward::DarkMatter(amount) => format!("{amount} Dark Matter"),
                    AchievementReward::Booster {
                        effect,
                        percent,
                        hours,
                    } => format!("Booster: {effect} {percent}% for {hours} hours"),
                };
                transaction
                    .execute(
                        "WITH saved AS (
                             INSERT INTO rewards (code, name, description, reward_type, value,
                                                  effect, duration_hours)
                             VALUES ($2, $3, 'For ' || $4, $5, $6, $7, $8)
                             ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name,
                                 reward_type = EXCLUDED.reward_type, value = EXCLUDED.value,
                                 effect = EXCLUDED.effect,
                                 duration_hours = EXCLUDED.duration_hours
                             RETURNING id
                         )
                         UPDATE achievements SET reward_id = saved.id FROM saved
                         WHERE achievements.id = $1",
                        &[
                            &achievement_id,
                            &before.get::<_, String>("code"),
                            &name,
                            &before.get::<_, String>("name"),
                            &kind,
                            value,
                            &effect,
                            &hours,
                        ],
                    )
                    .await?;
            }
        }
        let after = transaction.query_one(read, &[&achievement_id]).await?;
        action
            .finish(Some(state_of(&before)), Some(state_of(&after)))
            .await
    }

    /// Returns the number of the season.
    pub async fn create_season(
        &self,
        actor: &StaffActor,
        input: &SeasonInput,
        reason: &str,
    ) -> Result<i32, StaffError> {
        let mut client = self.staff_connection().await?;
        let mut action = begin(
            &mut client,
            actor,
            "season.create",
            StaffTarget::in_universe(input.universe_id, "season", "new", None),
            reason,
        )
        .await?;
        let staff_id = actor.user_id().unwrap_or_default();
        // The column is shorter than a command number can be.
        let digest = Sha256::digest(format!(
            "{}:{staff_id}:{}",
            input.universe_id, input.command_id
        ));
        let code = digest[..16]
            .iter()
            .fold("season-".to_string(), |code, byte| {
                format!("{code}{byte:02x}")
            });
        let transaction = action.transaction();
        let now: i64 = transaction
            .query_one("SELECT EXTRACT(EPOCH FROM now())::BIGINT AS now", &[])
            .await?
            .get("now");
        if let Err(refusal) = check_season(input, now) {
            return Err(action.refuse(refusal).await);
        }
        let created = transaction
            .query_opt(
                "INSERT INTO ladders (code, name, description, universe_id, category, basis,
                                      rewards, start_time, end_time)
                 SELECT $1, $2, $3, id, $5, $6, $7, to_timestamp($8::BIGINT) AT TIME ZONE 'UTC',
                        to_timestamp($9::BIGINT) AT TIME ZONE 'UTC'
                 FROM universes WHERE id = $4
                 ON CONFLICT (code) DO NOTHING RETURNING id",
                &[
                    &code,
                    &input.name.trim(),
                    &input.description.trim(),
                    &input.universe_id,
                    &input.category.key(),
                    &input.basis.key(),
                    &Json(&input.rewards),
                    &input.starts_at_unix,
                    &input.ends_at_unix,
                ],
            )
            .await?;
        let Some(created) = created else {
            // The same request again, or no such universe.
            let known = transaction
                .query_opt("SELECT id FROM ladders WHERE code = $1", &[&code])
                .await?;
            return match known {
                Some(known) => Ok(known.get("id")),
                None => Err(action.refuse(StaffError::NotFound).await),
            };
        };
        let season_id: i32 = created.get("id");
        action.set_target_id(season_id);
        action
            .finish(
                None,
                Some(json!({
                    "name": input.name.trim(),
                    "category": input.category,
                    "basis": input.basis,
                    "rewards": input.rewards,
                    "startsAt": input.starts_at_unix,
                    "endsAt": input.ends_at_unix,
                })),
            )
            .await?;
        Ok(season_id)
    }

    /// Ends a season without a ranking or rewards. A closed one stays.
    pub async fn cancel_season(
        &self,
        actor: &StaffActor,
        universe_id: i64,
        season_id: i32,
        reason: &str,
    ) -> Result<(), StaffError> {
        let mut client = self.staff_connection().await?;
        let action = begin(
            &mut client,
            actor,
            "season.cancel",
            StaffTarget::in_universe(universe_id, "season", season_id, None),
            reason,
        )
        .await?;
        let found = action
            .transaction()
            .query_opt(
                "SELECT closed_at IS NOT NULL OR cancelled_at IS NOT NULL AS is_over
                 FROM ladders WHERE id = $1 AND universe_id = $2 FOR UPDATE",
                &[&season_id, &universe_id],
            )
            .await?;
        let refusal = match found.map(|row| row.get::<_, bool>("is_over")) {
            None => Some(StaffError::NotFound),
            Some(true) => Some(StaffError::Conflict("season_is_over")),
            Some(false) => None,
        };
        if let Some(refusal) = refusal {
            return Err(action.refuse(refusal).await);
        }
        action
            .transaction()
            .execute(
                "UPDATE ladders SET cancelled_at = now() WHERE id = $1",
                &[&season_id],
            )
            .await?;
        action
            .finish(
                Some(json!({"cancelled": false})),
                Some(json!({"cancelled": true})),
            )
            .await
    }
}

async fn begin<'a>(
    client: &'a mut deadpool_postgres::Client,
    actor: &'a StaffActor,
    name: &'static str,
    target: StaffTarget,
    reason: &str,
) -> Result<StaffAction<'a>, StaffError> {
    let action = StaffAction::begin(
        client,
        actor,
        StaffActionSpec {
            name,
            permission: Permission::GameEvents,
            destructive: false,
            target,
            reason: Some(reason.to_string()),
        },
    )
    .await?;
    if reason.trim().is_empty() {
        return Err(action.refuse(StaffError::Invalid("reason_required")).await);
    }
    Ok(action)
}

fn check_change(change: &AchievementChange) -> Result<(), StaffError> {
    if change
        .points
        .is_some_and(|points| !(0..=MAX_POINTS).contains(&points))
    {
        return Err(StaffError::Invalid("points"));
    }
    let valid = match &change.reward {
        None | Some(None) => true,
        Some(Some(AchievementReward::DarkMatter(amount))) => (1..=MAX_DARK_MATTER).contains(amount),
        Some(Some(AchievementReward::Booster {
            effect,
            percent,
            hours,
        })) => {
            (1..=100).contains(percent)
                && (1..=720).contains(hours)
                && ModifierEffect::ALL
                    .iter()
                    .any(|known| known.key() == effect)
        }
    };
    if valid {
        Ok(())
    } else {
        Err(StaffError::Invalid("reward"))
    }
}

fn check_season(input: &SeasonInput, now: i64) -> Result<(), StaffError> {
    if !(8..=64).contains(&input.command_id.len())
        || !input.command_id.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(StaffError::Invalid("command_id"));
    }
    if !(1..=100).contains(&input.name.trim().chars().count()) {
        return Err(StaffError::Invalid("name"));
    }
    if input.description.trim().chars().count() > 1_000 {
        return Err(StaffError::Invalid("description"));
    }
    if input.starts_at_unix < now - LATE_START_SECONDS
        || input.ends_at_unix <= input.starts_at_unix
        || input.ends_at_unix <= now
        || input.ends_at_unix.saturating_sub(input.starts_at_unix) > MAX_SEASON_SECONDS
    {
        return Err(StaffError::Invalid("dates"));
    }
    if !season_rewards_are_valid(&input.rewards) {
        return Err(StaffError::Invalid("rewards"));
    }
    Ok(())
}

fn state_of(row: &Row) -> serde_json::Value {
    json!({
        "active": row.get::<_, bool>("is_active"),
        "points": row.get::<_, i32>("points"),
        "reward": match reward_of(row) {
            None => serde_json::Value::Null,
            Some(AchievementReward::DarkMatter(amount)) => json!({"darkMatter": amount}),
            Some(AchievementReward::Booster { effect, percent, hours }) => {
                json!({"effect": effect, "percent": percent, "hours": hours})
            }
        },
    })
}
