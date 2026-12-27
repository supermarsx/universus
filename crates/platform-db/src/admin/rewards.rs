//! What staff give for play: single achievements, badges and rewards, the rewards
//! in the catalogue, and seasons (ACH-008, ACH-011, ACT-020). Nothing here takes
//! away what players have earned.

use game_achievements::{MAX_DARK_MATTER, MAX_POINTS};
use game_leaderboard::{season_rewards_are_valid, ScoreCategory, SeasonBasis, SeasonReward};
use platform_auth::Permission;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_postgres::types::Json;
use tokio_postgres::Row;

use super::grants::{set_price, Amount};
use super::{events, Done, TimedPlayerEvent, Work};
use crate::achievements::{give_achievement, give_badge, give_reward, reward_of};
use crate::rbac::GIFT_NOT_POSSIBLE;
use crate::{AchievementReward, ModifierEffect, StaffError, StaffTarget};

const MAX_SEASON_SECONDS: i64 = 366 * 86_400;
/// How far in the past a start may be: the time it takes to send the form.
const LATE_START_SECONDS: i64 = 300;

/// Fields that are `None` keep their value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AchievementChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translations: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threshold: Option<i64>,
    pub is_active: Option<bool>,
    pub points: Option<i32>,
    pub reward: RewardChange,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RewardChange {
    #[default]
    Keep,
    TakeAway,
    Set(AchievementReward),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonInput {
    pub universe_id: i64,
    pub name: String,
    pub description: String,
    pub category: ScoreCategory,
    pub basis: SeasonBasis,
    pub rewards: Vec<SeasonReward>,
    pub starts_at_unix: i64,
    pub ends_at_unix: i64,
}

/// What one player is given by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gift {
    Achievement(i32),
    Badge(i32),
    Reward(i32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameRewardChange {
    /// As if the player had earned it, with what it pays.
    Give {
        user_id: i32,
        gift: Gift,
    },
    /// An entry of the catalogue, for everybody who earns it from now on.
    Achievement {
        id: i32,
        change: AchievementChange,
    },
    SetAchievementsActive {
        ids: Vec<i32>,
        active: bool,
    },
    CreateEvent(TimedPlayerEvent),
    SetEventEnabled {
        universe_id: i64,
        id: i32,
        enabled: bool,
        revision: Option<i32>,
    },
    CancelEvent {
        universe_id: i64,
        id: i32,
    },
    CreateSeason(SeasonInput),
    /// Ends a season without a ranking or rewards. A closed one stays.
    CancelSeason {
        universe_id: i64,
        season_id: i32,
    },
}

impl GameRewardChange {
    pub(super) const fn name(&self) -> &'static str {
        match self {
            Self::Give { gift, .. } => match gift {
                Gift::Achievement(_) => "player.achievement",
                Gift::Badge(_) => "player.badge",
                Gift::Reward(_) => "player.reward",
            },
            Self::Achievement { .. } | Self::SetAchievementsActive { .. } => "achievement.change",
            Self::CreateEvent(_) => "player_event.create",
            Self::SetEventEnabled { enabled: true, .. } => "player_event.enable",
            Self::SetEventEnabled { enabled: false, .. } => "player_event.disable",
            Self::CancelEvent { .. } => "player_event.cancel",
            Self::CreateSeason(_) => "season.create",
            Self::CancelSeason { .. } => "season.cancel",
        }
    }

    pub(super) const fn permission(&self) -> Permission {
        match self {
            // Given by hand, it is Dark Matter that staff give (ACT-007).
            Self::Give { .. } => Permission::PaymentsRefund,
            _ => Permission::GameEvents,
        }
    }

    /// `None` for a player, who is looked up.
    pub(super) fn target(&self) -> Option<StaffTarget> {
        match self {
            Self::Give { .. } => None,
            Self::Achievement { id, .. } => Some(StaffTarget::platform("achievement", id)),
            Self::SetAchievementsActive { .. } => {
                Some(StaffTarget::platform("achievement", "batch"))
            }
            Self::CreateEvent(input) => Some(StaffTarget::in_universe(
                input.universe_id,
                "player_event",
                "new",
                None,
            )),
            Self::SetEventEnabled {
                universe_id, id, ..
            }
            | Self::CancelEvent { universe_id, id } => Some(StaffTarget::in_universe(
                *universe_id,
                "player_event",
                id,
                None,
            )),
            Self::CreateSeason(input) => Some(StaffTarget::in_universe(
                input.universe_id,
                "season",
                "new",
                None,
            )),
            Self::CancelSeason {
                universe_id,
                season_id,
            } => Some(StaffTarget::in_universe(
                *universe_id,
                "season",
                season_id,
                None,
            )),
        }
    }

    /// Dark Matter that this gives, or `None`.
    pub(super) async fn amount(&self, work: &Work<'_>) -> Result<Option<Amount>, StaffError> {
        Ok(match self {
            Self::Give { user_id, gift } => {
                let row = match gift {
                    Gift::Badge(_) => return Ok(None),
                    Gift::Achievement(id) => {
                        work.transaction
                            .query_opt(
                                "SELECT rewards.value FROM achievements AS entry
                                 JOIN rewards ON rewards.id = entry.reward_id
                                 WHERE entry.id = $1 AND rewards.reward_type = 'dark_matter'
                                   AND NOT EXISTS (
                                       SELECT 1 FROM user_achievements AS earned
                                       WHERE earned.achievement_id = entry.id
                                         AND earned.user_id = $2 AND earned.unlocked_at IS NOT NULL)",
                                &[id, user_id],
                            )
                            .await?
                    }
                    Gift::Reward(id) => {
                        work.transaction
                            .query_opt(
                                "SELECT value FROM rewards
                                 WHERE id = $1 AND reward_type = 'dark_matter'
                                   AND NOT EXISTS (SELECT 1 FROM user_rewards
                                                   WHERE reward_id = $1 AND user_id = $2)",
                                &[id, user_id],
                            )
                            .await?
                    }
                };
                row.and_then(|row| row.get::<_, Option<i32>>(0))
                    .and_then(|amount| Amount::once(amount.into()))
            }
            Self::Achievement { id, change } => {
                check_change(change)?;
                let row = work.transaction.query_opt(
                    "SELECT entry.threshold, rewards.value FROM achievements AS entry
                     LEFT JOIN rewards ON rewards.id = entry.reward_id AND rewards.reward_type = 'dark_matter'
                     WHERE entry.id = $1 FOR UPDATE OF entry",
                    &[id],
                ).await?.ok_or(StaffError::NotFound)?;
                let prior: Option<i64> = row.get("threshold");
                let old = row.get::<_, Option<i32>>("value").unwrap_or(0);
                let new = match change.reward {
                    RewardChange::Keep => old,
                    RewardChange::Set(AchievementReward::DarkMatter(amount)) => amount,
                    _ => 0,
                };
                if change.threshold.is_some() && prior.is_none() {
                    return Err(StaffError::Invalid("threshold"));
                }
                // Making a currency reward easier to earn also changes its cost.
                let easier = change
                    .threshold
                    .zip(prior)
                    .is_some_and(|(next, previous)| next < previous);
                (new > old || (new > 0 && easier))
                    .then(|| Amount::for_everybody(new.into()))
                    .flatten()
            }
            Self::SetAchievementsActive { .. } => None,
            Self::CreateEvent(input) => input.amount(work).await?,
            Self::SetEventEnabled {
                universe_id,
                id,
                enabled,
                ..
            } => events::activation_amount(work, *universe_id, *id, *enabled).await?,
            Self::CancelEvent { .. } => None,
            Self::CreateSeason(input) => {
                if !season_rewards_are_valid(&input.rewards) {
                    return Err(StaffError::Invalid("rewards"));
                }
                Amount::once(
                    season_total(&input.rewards) + cosmetic_value(work, &input.rewards).await?,
                )
            }
            Self::CancelSeason { .. } => None,
        })
    }

    pub(super) async fn apply(&self, work: &Work<'_>) -> Result<Done, StaffError> {
        match self {
            Self::Give { user_id, gift } => give(work, *user_id, *gift).await,
            Self::Achievement { id, change } => change_achievement(work, *id, change).await,
            Self::SetAchievementsActive { ids, active } => set_active(work, ids, *active).await,
            Self::CreateEvent(input) => input.create(work).await,
            Self::SetEventEnabled {
                universe_id,
                id,
                enabled,
                revision,
            } => events::set_enabled(work, *universe_id, *id, *enabled, *revision).await,
            Self::CancelEvent { universe_id, id } => events::cancel(work, *universe_id, *id).await,
            Self::CreateSeason(input) => create_season(work, input).await,
            Self::CancelSeason {
                universe_id,
                season_id,
            } => cancel_season(work, *universe_id, *season_id).await,
        }
    }
}

/// What all ranks get together.
fn season_total(rewards: &[SeasonReward]) -> i64 {
    let mut before = 0;
    rewards
        .iter()
        .map(|step| {
            let ranks = i64::from(step.to_rank) - before;
            before = i64::from(step.to_rank);
            ranks.max(0) * i64::from(step.dark_matter.max(0))
        })
        .sum()
}

/// The second person gets the same answer, if it became so while the gift waited.
async fn give(work: &Work<'_>, user_id: i32, gift: Gift) -> Result<Done, StaffError> {
    // Who reads the answer. That of an assistant is kept with its request, where
    // others read it, so it never tells more.
    let reader = work.actor.user_id().filter(|_| !work.actor.is_mcp());
    let player = work
        .transaction
        .query_opt(
            "SELECT is_banned,
                    EXISTS (SELECT 1 FROM privacy_held_accounts AS held
                            WHERE held.user_id = users.id) AS is_held,
                    COALESCE(staff_can($2, universe_id, $3), FALSE) AS may_know
             FROM users WHERE id = $1 AND privacy_erased_at IS NULL FOR NO KEY UPDATE OF users",
            &[&user_id, &reader, &Permission::PrivacyRead.as_str()],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    // What a held account has is evidence and stays as it is.
    let cause = match (player.get("is_banned"), player.get("is_held")) {
        (false, false) => None,
        (true, _) => Some("player_banned"),
        (false, true) => Some("player_held"),
    };
    if let Some(cause) = cause {
        return Err(StaffError::Conflict(if player.get("may_know") {
            cause
        } else {
            GIFT_NOT_POSSIBLE
        }));
    }
    let by = format!("staff:{}", work.staff_id);
    let given = match gift {
        Gift::Achievement(id) => give_achievement(work.transaction, user_id, id, &by).await,
        Gift::Badge(id) => give_badge(work.transaction, user_id, id).await,
        Gift::Reward(id) => give_reward(work.transaction, user_id, id).await,
    }
    .map_err(StaffError::Database)?
    .ok_or(StaffError::NotFound)?;
    if !given {
        return Err(StaffError::Conflict("already_given"));
    }
    let (kind, id) = match gift {
        Gift::Achievement(id) => ("achievementId", id),
        Gift::Badge(id) => ("badgeId", id),
        Gift::Reward(id) => ("rewardId", id),
    };
    Ok(Done::new(
        json!({ "given": false }),
        json!({ "given": true, kind: id }),
    ))
}

async fn set_active(work: &Work<'_>, ids: &[i32], active: bool) -> Result<Done, StaffError> {
    if !(1..=250).contains(&ids.len())
        || ids.iter().any(|id| *id <= 0)
        || ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len()
    {
        return Err(StaffError::Invalid("ids"));
    }
    let entries = work
        .transaction
        .query(
            "SELECT id, is_active FROM achievements WHERE id = ANY($1) ORDER BY id FOR UPDATE",
            &[&ids],
        )
        .await?;
    if entries.len() != ids.len() {
        return Err(StaffError::NotFound);
    }
    let before: Vec<_> = entries
        .iter()
        .map(|row| {
            json!({
                "id":row.get::<_,i32>("id"), "active":row.get::<_,bool>("is_active")
            })
        })
        .collect();
    work.transaction
        .execute(
            "UPDATE achievements SET is_active = $2 WHERE id = ANY($1)",
            &[&ids, &active],
        )
        .await?;
    if active {
        for row in entries
            .iter()
            .filter(|row| !row.get::<_, bool>("is_active"))
        {
            set_price(work, "achievement", &row.get::<_, i32>("id").to_string()).await?;
        }
    }
    let answer = json!({"ids":ids, "active":active});
    Ok(Done {
        before: json!({"entries":before}),
        after: answer.clone(),
        answer,
    })
}

async fn change_achievement(
    work: &Work<'_>,
    achievement_id: i32,
    change: &AchievementChange,
) -> Result<Done, StaffError> {
    check_change(change)?;
    let read = "SELECT entry.code, entry.name, entry.points, entry.is_active,
                       entry.description, entry.translations, entry.art, entry.is_secret, entry.threshold,
                       rewards.reward_type, rewards.value AS reward_value, rewards.effect,
                       rewards.duration_hours
                FROM achievements AS entry
                LEFT JOIN rewards ON rewards.id = entry.reward_id
                WHERE entry.id = $1 FOR UPDATE OF entry";
    let transaction = work.transaction;
    let before = transaction
        .query_opt(read, &[&achievement_id])
        .await?
        .ok_or(StaffError::NotFound)?;
    let previous: Value = before.get("translations");
    let mut translations = change
        .translations
        .clone()
        .unwrap_or_else(|| previous.clone());
    let english = change
        .translations
        .as_ref()
        .and_then(|value| value.get("en-US"));
    let name = change
        .name
        .clone()
        .or_else(|| english?.get("name")?.as_str().map(String::from))
        .unwrap_or_else(|| before.get::<_, String>("name"));
    let description = change
        .description
        .clone()
        .or_else(|| english?.get("description")?.as_str().map(String::from))
        .unwrap_or_else(|| before.get::<_, String>("description"));
    // English is edited via the base fields. A replacement of just the five
    // other locales must not lose the English override on the public client.
    if change.name.is_some()
        || change.description.is_some()
        || english.is_some()
        || (change.translations.is_some() && previous.get("en-US").is_some())
    {
        translations["en-US"] = json!({"name":name,"description":description});
    }
    transaction
        .execute(
            "UPDATE achievements SET is_active = COALESCE($2, is_active),
                    points = COALESCE($3, points), name=$4, description=$5,
                    art=NULLIF(COALESCE($6, art), ''), translations=$7,
                    is_secret=COALESCE($8, is_secret), threshold=COALESCE($9, threshold)
             WHERE id = $1",
            &[
                &achievement_id,
                &change.is_active,
                &change.points,
                &name,
                &description,
                &change.art,
                &translations,
                &change.secret,
                &change.threshold,
            ],
        )
        .await?;
    match &change.reward {
        RewardChange::Keep => {}
        RewardChange::TakeAway => {
            transaction
                .execute(
                    "UPDATE achievements SET reward_id = NULL WHERE id = $1",
                    &[&achievement_id],
                )
                .await?;
        }
        RewardChange::Set(reward) => {
            let (kind, value, effect, hours) = match reward {
                AchievementReward::DarkMatter(amount) => ("dark_matter", amount, None, None),
                AchievementReward::Booster {
                    effect,
                    percent,
                    hours,
                } => ("booster", percent, Some(effect), Some(hours)),
            };
            let reward_name = match reward {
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
                             description = EXCLUDED.description, reward_type = EXCLUDED.reward_type, value = EXCLUDED.value,
                             effect = EXCLUDED.effect,
                             duration_hours = EXCLUDED.duration_hours
                         RETURNING id
                     )
                     UPDATE achievements SET reward_id = saved.id FROM saved
                     WHERE achievements.id = $1",
                    &[
                        &achievement_id,
                        &before.get::<_, String>("code"),
                        &reward_name,
                        &name,
                        &kind,
                        value,
                        &effect,
                        &hours,
                    ],
                )
                .await?;
        }
    }
    let easier = change
        .threshold
        .zip(before.get::<_, Option<i64>>("threshold"))
        .is_some_and(|(next, previous)| next < previous);
    if matches!(change.reward, RewardChange::Set(_))
        || easier
        || (change.is_active == Some(true) && !before.get::<_, bool>("is_active"))
    {
        set_price(work, "achievement", &achievement_id.to_string()).await?;
    }
    let after = transaction.query_one(read, &[&achievement_id]).await?;
    Ok(Done {
        before: state_of(&before),
        after: state_of(&after),
        answer: json!({ "id": achievement_id }),
    })
}

// Count each shop item against the same grant budget as its Dark Matter price.
async fn cosmetic_value(work: &Work<'_>, rewards: &[SeasonReward]) -> Result<i64, StaffError> {
    let mut before = 0;
    let mut value = 0;
    for step in rewards {
        if let Some(code) = &step.cosmetic {
            let price: i32 = work
                .transaction
                .query_opt(
                    "SELECT price FROM cosmetics
                 WHERE code=$1 AND active AND price IS NOT NULL FOR SHARE",
                    &[code],
                )
                .await?
                .ok_or(StaffError::Invalid("rewards"))?
                .get(0);
            value += i64::from(step.to_rank - before) * i64::from(price);
        }
        before = step.to_rank;
    }
    Ok(value)
}

async fn create_season(work: &Work<'_>, input: &SeasonInput) -> Result<Done, StaffError> {
    let now: i64 = work
        .transaction
        .query_one("SELECT unix_seconds(now()) AS now", &[])
        .await?
        .get("now");
    check_season(input, now)?;
    cosmetic_value(work, &input.rewards).await?;
    let season_id: i32 = work
        .transaction
        .query_opt(
            "INSERT INTO ladders (code, name, description, universe_id, category, basis,
                                  rewards, start_time, end_time, created_by, approved_by)
             SELECT 'season-' || replace(gen_random_uuid()::TEXT, '-', ''), $1, $2, id, $4, $5, $6,
                    to_timestamp($7::BIGINT) AT TIME ZONE 'UTC',
                    to_timestamp($8::BIGINT) AT TIME ZONE 'UTC', $9, $10
             FROM universes WHERE id = $3 RETURNING id",
            &[
                &input.name.trim(),
                &input.description.trim(),
                &input.universe_id,
                &input.category.key(),
                &input.basis.key(),
                &Json(&input.rewards),
                &input.starts_at_unix,
                &input.ends_at_unix,
                &work.staff_id,
                &work.approved_by,
            ],
        )
        .await?
        .ok_or(StaffError::NotFound)?
        .get("id");
    Ok(Done {
        before: Value::Null,
        after: json!({
            "name": input.name.trim(),
            "category": input.category,
            "basis": input.basis,
            "rewards": input.rewards,
            "startsAt": input.starts_at_unix,
            "endsAt": input.ends_at_unix,
        }),
        answer: json!({ "id": season_id, "seasonId": season_id }),
    })
}

async fn cancel_season(
    work: &Work<'_>,
    universe_id: i64,
    season_id: i32,
) -> Result<Done, StaffError> {
    let is_over: bool = work
        .transaction
        .query_opt(
            "SELECT closed_at IS NOT NULL OR cancelled_at IS NOT NULL AS is_over
             FROM ladders WHERE id = $1 AND universe_id = $2 FOR UPDATE",
            &[&season_id, &universe_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?
        .get("is_over");
    if is_over {
        return Err(StaffError::Conflict("season_is_over"));
    }
    work.transaction
        .execute(
            "UPDATE ladders SET cancelled_at = now() WHERE id = $1",
            &[&season_id],
        )
        .await?;
    Ok(Done {
        before: json!({ "cancelled": false }),
        after: json!({ "cancelled": true }),
        answer: json!({ "id": season_id }),
    })
}

// Only identifiers on the two public icon sheets, never a URL or markup.
const ACHIEVEMENT_ART: &[&str] = &[
    "first_fleet",
    "fleet_commander",
    "fleet_admiral",
    "first_colony",
    "star_empire",
    "moonrise",
    "pathfinder",
    "deep_space_veteran",
    "secret_expedition",
    "eyes_in_the_dark",
    "spymaster",
    "million_metal",
    "crystal_cutter",
    "deuterium_refiner",
    "metal_empire",
    "foundations",
    "architect",
    "megastructure",
    "apprentice",
    "scholar",
    "shipwright",
    "arsenal",
    "first_trade",
    "merchant",
    "first_victory",
    "iron_wall",
    "battle_hardened",
    "conqueror",
    "alliance_member",
    "first_war_won",
    "alliance_diplomat",
    "season_podium",
];

fn valid_label(text: &str, limit: usize) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= limit
        && !text
            .chars()
            .any(|c| c.is_control() && !(limit == 1000 && c == '\n'))
}

fn check_change(change: &AchievementChange) -> Result<(), StaffError> {
    if change.name.as_deref().is_some_and(|s| !valid_label(s, 128)) {
        return Err(StaffError::Invalid("name"));
    }
    if change
        .description
        .as_deref()
        .is_some_and(|s| !valid_label(s, 1000))
    {
        return Err(StaffError::Invalid("description"));
    }
    if change
        .art
        .as_deref()
        .is_some_and(|art| !art.is_empty() && !ACHIEVEMENT_ART.contains(&art))
    {
        return Err(StaffError::Invalid("art"));
    }
    if change
        .threshold
        .is_some_and(|n| !(1..=9_007_199_254_740_991).contains(&n))
    {
        return Err(StaffError::Invalid("threshold"));
    }
    if let Some(labels) = &change.translations {
        let locales = labels
            .as_object()
            .ok_or(StaffError::Invalid("translations"))?;
        for (locale, fields) in locales {
            if !matches!(
                locale.as_str(),
                "en-US" | "de-DE" | "es-ES" | "fr-FR" | "it-IT" | "pt-PT"
            ) || !fields.as_object().is_some_and(|map| map.len() == 2)
                || !fields["name"].as_str().is_some_and(|s| valid_label(s, 128))
                || !fields["description"]
                    .as_str()
                    .is_some_and(|s| valid_label(s, 1000))
            {
                return Err(StaffError::Invalid("translations"));
            }
        }
    }
    if change
        .points
        .is_some_and(|points| !(0..=MAX_POINTS).contains(&points))
    {
        return Err(StaffError::Invalid("points"));
    }
    let valid = match &change.reward {
        RewardChange::Keep | RewardChange::TakeAway => true,
        RewardChange::Set(AchievementReward::DarkMatter(amount)) => {
            (1..=MAX_DARK_MATTER).contains(amount)
        }
        RewardChange::Set(AchievementReward::Booster {
            effect,
            percent,
            hours,
        }) => {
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

pub(super) fn check_season(input: &SeasonInput, now: i64) -> Result<(), StaffError> {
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

fn state_of(row: &Row) -> Value {
    json!({
        "active": row.get::<_, bool>("is_active"),
        "name": row.get::<_,String>("name"),
        "description": row.get::<_,String>("description"),
        "art": row.get::<_,Option<String>>("art"),
        "translations": row.get::<_,Value>("translations"),
        "secret": row.get::<_,bool>("is_secret"),
        "threshold": row.get::<_,Option<i64>>("threshold"),
        "points": row.get::<_, i32>("points"),
        "reward": match reward_of(row) {
            None => Value::Null,
            Some(AchievementReward::DarkMatter(amount)) => json!({"darkMatter": amount}),
            Some(AchievementReward::Booster { effect, percent, hours }) => {
                json!({"effect": effect, "percent": percent, "hours": hours})
            }
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_season_costs_what_all_its_ranks_get() {
        let step = |to_rank, dark_matter| SeasonReward {
            to_rank,
            dark_matter,
            cosmetic: None,
        };
        assert_eq!(season_total(&[]), 0);
        assert_eq!(
            season_total(&[step(1, 5_000), step(3, 1_000), step(10, 100)]),
            5_000 + 2 * 1_000 + 7 * 100
        );
    }
}
