//! Achievements, badges, rewards and seasons (ACH-001 to ACH-014).
//!
//! There is no route that reports progress: it comes from what the game stored.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use platform_db::{
    AchievementReward, AchievementRow, BadgeChoice, BadgeRow, Database, DbResult, SeasonRow,
    SeasonStandingRow, SeasonState,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::leaderboard::{player, unavailable};
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, service_unavailable, success, Rejection};

const STANDINGS_SHOWN: i64 = 100;
const HALL_OF_FAME_PLACES: i64 = 3;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/achievements", ActorPolicy::Public),
    rule!("GET", "/api/achievements/badges", ActorPolicy::Public),
    rule!("GET", "/api/achievements/rewards", ActorPolicy::Public),
    // These name players.
    rule!("GET", "/api/achievements/hall-of-fame", ActorPolicy::Player),
    rule!("GET", "/api/achievements/ladders", ActorPolicy::Player),
    rule!("GET", "/api/achievements/events", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/achievements/events/:id/claim",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/achievements/check-in", ActorPolicy::Player),
    rule!("POST", "/api/achievements/check-in", ActorPolicy::Player),
    rule!("GET", "/api/achievements/ladders/:id", ActorPolicy::Player),
    rule!("PUT", "/api/achievements/badges/shown", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/achievements/user/:user_id/achievements",
        ActorPolicy::SelfOrAdminPath {
            parameter: "user_id"
        }
    ),
    rule!(
        "GET",
        "/api/achievements/user/:user_id/badges",
        ActorPolicy::SelfOrAdminPath {
            parameter: "user_id"
        }
    ),
    rule!(
        "GET",
        "/api/achievements/user/:user_id/rewards",
        ActorPolicy::SelfOrAdminPath {
            parameter: "user_id"
        }
    ),
    // Staff give through the admin API, where its rules are (ACT-020).
    rule!(
        "POST",
        "/api/achievements/user/:user_id/achievements/:achievement_id",
        ActorPolicy::Service {
            scope: "achievements.write"
        }
    ),
    rule!(
        "POST",
        "/api/achievements/user/:user_id/badges/:badge_id",
        ActorPolicy::Service {
            scope: "achievements.write"
        }
    ),
    rule!(
        "POST",
        "/api/achievements/user/:user_id/rewards/:reward_id",
        ActorPolicy::Service {
            scope: "achievements.write"
        }
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/achievements", get(catalogue_handler))
        .route("/api/achievements/badges", get(badges_handler))
        .route("/api/achievements/badges/shown", put(show_badges_handler))
        .route("/api/achievements/rewards", get(rewards_handler))
        .route("/api/achievements/ladders", get(seasons_handler))
        .route(
            "/api/achievements/check-in",
            get(check_in).post(claim_check_in),
        )
        .route("/api/achievements/events", get(timed_events))
        .route("/api/achievements/events/:id/claim", post(claim_event))
        .route("/api/achievements/ladders/:id", get(season_handler))
        .route("/api/achievements/hall-of-fame", get(hall_of_fame_handler))
        .route(
            "/api/achievements/user/:user_id/achievements",
            get(user_achievements_handler),
        )
        .route(
            "/api/achievements/user/:user_id/badges",
            get(user_badges_handler),
        )
        .route(
            "/api/achievements/user/:user_id/rewards",
            get(user_rewards_handler),
        )
        .route(
            "/api/achievements/user/:user_id/achievements/:achievement_id",
            post(grant_achievement_handler),
        )
        .route(
            "/api/achievements/user/:user_id/badges/:badge_id",
            post(grant_badge_handler),
        )
        .route(
            "/api/achievements/user/:user_id/rewards/:reward_id",
            post(grant_reward_handler),
        )
}

type Db = Extension<Option<Database>>;

fn connected(db: Option<Database>) -> Result<Database, Rejection> {
    db.ok_or_else(|| Rejection::from(service_unavailable("Achievements are unavailable")))
}

fn found<T>(result: DbResult<T>) -> Result<T, Rejection> {
    result.map_err(|error| unavailable("achievements", &error))
}

fn answer(result: Result<Value, Rejection>) -> Response {
    match result {
        Ok(value) => success(value),
        Err(refused) => refused.into_response(),
    }
}

async fn catalogue_handler(Extension(db): Db) -> Response {
    answer(
        async {
            let rows = found(connected(db)?.achievement_catalogue().await)?;
            Ok(rows.iter().map(achievement_json).collect())
        }
        .await,
    )
}

async fn badges_handler(Extension(db): Db) -> Response {
    answer(
        async {
            let rows = found(connected(db)?.badges_of(None).await)?;
            Ok(rows.iter().map(badge_json).collect())
        }
        .await,
    )
}

/// What can be won, by achievement.
async fn rewards_handler(Extension(db): Db) -> Response {
    answer(
        async {
            let rows = found(connected(db)?.achievement_catalogue().await)?;
            Ok(rows
                .iter()
                .filter(|row| row.reward.is_some())
                .map(|row| json!({"achievement": row.code, "reward": reward_json(row)}))
                .collect())
        }
        .await,
    )
}

async fn user_achievements_handler(Extension(db): Db, Path(user_id): Path<String>) -> Response {
    answer(
        async {
            let rows = found(connected(db)?.achievements_of(number(&user_id)?).await)?;
            Ok(rows.iter().map(achievement_json).collect())
        }
        .await,
    )
}

async fn user_badges_handler(Extension(db): Db, Path(user_id): Path<String>) -> Response {
    answer(
        async {
            let rows = found(connected(db)?.badges_of(Some(number(&user_id)?)).await)?;
            Ok(rows
                .iter()
                .filter(|row| row.earned_at_unix.is_some())
                .map(|row| {
                    let mut badge = badge_json(row);
                    badge["visibility"] = json!(row.visibility);
                    badge["public"] = json!(row.public);
                    badge
                })
                .collect())
        }
        .await,
    )
}

async fn user_rewards_handler(Extension(db): Db, Path(user_id): Path<String>) -> Response {
    answer(
        async {
            let rows = found(connected(db)?.rewards_of(number(&user_id)?).await)?;
            Ok(rows
                .iter()
                .map(|(id, name, amount, at)| {
                    json!({"id": id, "name": name, "amount": amount, "grantedAt": at})
                })
                .collect())
        }
        .await,
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShownBadges {
    visibility: Option<String>,
    badge_ids: Option<Vec<i32>>,
}

async fn show_badges_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Result<Json<ShownBadges>, JsonRejection>,
) -> Response {
    let Ok(Json(choice)) = payload else {
        return bad_request("Invalid badge choice");
    };
    answer(
        async {
            let (database, user_id, _) = player(&user.user_id, db).await?;
            let visibility = match (choice.visibility.as_deref(), choice.badge_ids.as_deref()) {
                (Some(mode), _) => mode,
                (None, Some([])) => "none",
                (None, Some(_)) => "selected",
                (None, None) => return Err(Rejection::from(bad_request("Missing badge choice"))),
            };
            let ids = choice.badge_ids.unwrap_or_default();
            match found(
                database
                    .set_badge_visibility(user_id, visibility, &ids)
                    .await,
            )? {
                BadgeChoice::Saved => Ok(json!({"badgeIds": ids, "visibility": visibility})),
                BadgeChoice::Invalid => Err(Rejection::from(bad_request(
                    "Choose up to three different badges",
                ))),
                BadgeChoice::NotEarned => Err(Rejection::from(bad_request(
                    "You have not earned this badge",
                ))),
            }
        }
        .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Day {
    day: String,
}

async fn timed_events(AuthUser(user): AuthUser, Extension(db): Db) -> Response {
    answer(
        async {
            let (database, id, _) = player(&user.user_id, db).await?;
            found(database.timed_events_for_player(id).await)
        }
        .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimEvent {}

async fn claim_event(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(event): Path<String>,
    payload: Result<Json<ClaimEvent>, JsonRejection>,
) -> Response {
    if payload.is_err() {
        return bad_request("Invalid claim");
    }
    answer(
        async {
            let (database, id, _) = player(&user.user_id, db).await?;
            found(database.claim_timed_event(id, number(&event)?).await)?.ok_or_else(|| {
                Rejection::from(crate::response::conflict("Event reward unavailable"))
            })
        }
        .await,
    )
}

async fn check_in(AuthUser(user): AuthUser, Extension(db): Db) -> Response {
    answer(
        async {
            let (database, user_id, _) = player(&user.user_id, db).await?;
            found(database.daily_check_in(user_id, None).await)
        }
        .await,
    )
}

async fn claim_check_in(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Result<Json<Day>, JsonRejection>,
) -> Response {
    let Ok(Json(day)) = payload else {
        return bad_request("Invalid check-in day");
    };
    answer(
        async {
            let (database, user_id, _) = player(&user.user_id, db).await?;
            found(database.daily_check_in(user_id, Some(&day.day)).await)
        }
        .await,
    )
}

async fn seasons_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Response {
    answer(
        async {
            let (database, _, universe_id) = player(&user.user_id, db).await?;
            let seasons = found(database.seasons(universe_id, false).await)?;
            Ok(seasons.iter().map(season_json).collect())
        }
        .await,
    )
}

async fn season_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(season_id): Path<String>,
) -> Response {
    answer(
        async {
            let season_id = number(&season_id)?;
            let (database, user_id, universe_id) = player(&user.user_id, db).await?;
            let standings = found(
                database
                    .season_standings(universe_id, season_id, Some(user_id), STANDINGS_SHOWN)
                    .await,
            )?
            .ok_or_else(|| Rejection::from(not_found("No such season")))?;
            Ok(json!({
                "season": season_json(&standings.season),
                "entries": standings.top.iter().map(standing_json).collect::<Vec<_>>(),
                "own": standings.own.as_ref().map(standing_json),
            }))
        }
        .await,
    )
}

#[derive(Debug, Deserialize)]
struct HallOfFameQuery {
    limit: Option<usize>,
}

/// The best of the seasons that are over, latest first.
async fn hall_of_fame_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Query(query): Query<HallOfFameQuery>,
) -> Response {
    answer(
        async {
            let (database, _, universe_id) = player(&user.user_id, db).await?;
            let limit = query.limit.unwrap_or(20).clamp(1, 50);
            let mut entries = Vec::new();
            for season in found(database.seasons(universe_id, false).await)?
                .into_iter()
                .filter(|season| season.ranking_is_final)
                .take(limit)
            {
                let standings = found(
                    database
                        .season_standings(universe_id, season.id, None, HALL_OF_FAME_PLACES)
                        .await,
                )?;
                entries.push(json!({
                    "season": season_json(&season),
                    "winners": standings
                        .iter()
                        .flat_map(|standings| &standings.top)
                        .map(standing_json)
                        .collect::<Vec<_>>(),
                }));
            }
            Ok(entries.into())
        }
        .await,
    )
}

async fn grant_achievement_handler(
    Extension(db): Db,
    Path((user_id, achievement_id)): Path<(String, String)>,
) -> Response {
    answer(
        async {
            let (user_id, achievement_id) = (number(&user_id)?, number(&achievement_id)?);
            granted(
                connected(db)?
                    .grant_achievement(user_id, achievement_id, "service")
                    .await,
            )
        }
        .await,
    )
}

async fn grant_badge_handler(
    Extension(db): Db,
    Path((user_id, badge_id)): Path<(String, String)>,
) -> Response {
    answer(
        async {
            let (user_id, badge_id) = (number(&user_id)?, number(&badge_id)?);
            granted(connected(db)?.grant_badge(user_id, badge_id).await)
        }
        .await,
    )
}

async fn grant_reward_handler(
    Extension(db): Db,
    Path((user_id, reward_id)): Path<(String, String)>,
) -> Response {
    answer(
        async {
            let (user_id, reward_id) = (number(&user_id)?, number(&reward_id)?);
            granted(connected(db)?.grant_reward(user_id, reward_id).await)
        }
        .await,
    )
}

fn granted(result: DbResult<Option<bool>>) -> Result<Value, Rejection> {
    match found(result)? {
        Some(is_new) => Ok(json!({"success": true, "new": is_new})),
        None => Err(Rejection::from(not_found("No such player or entry"))),
    }
}

fn number(value: &str) -> Result<i32, Rejection> {
    value
        .parse::<i32>()
        .ok()
        .filter(|number| *number > 0)
        .ok_or_else(|| Rejection::from(bad_request("Invalid id")))
}

/// `name` and `description` are English; clients translate by `code`.
fn percentage(amount: i64, total: i64) -> Option<f64> {
    (total > 0).then(|| {
        let scaled = i128::from(amount.clamp(0, total)) * 10_000;
        let basis_points = (scaled + i128::from(total / 2)) / i128::from(total);
        basis_points as f64 / 100.0
    })
}

fn rarity(rate: f64) -> &'static str {
    match rate {
        x if x < 1.0 => "legendary",
        x if x < 5.0 => "epic",
        x if x < 15.0 => "rare",
        x if x < 40.0 => "uncommon",
        _ => "common",
    }
}

fn achievement_json(row: &AchievementRow) -> Value {
    let mut entry = json!({
        "id": row.id,
        "code": row.code,
        "name": row.name,
        "description": row.description,
        "category": row.category,
        "tier": row.tier,
        "points": row.points,
        "isSecret": row.is_secret,
        "statistic": row.statistic,
        "threshold": row.threshold,
        "progress": row.progress,
        "unlocked": row.unlocked_at_unix.is_some(),
        "unlockedAt": row.unlocked_at_unix,
        "badge": row.badge_code,
        "reward": reward_json(row),
    });
    if !row.is_secret || row.unlocked_at_unix.is_some() {
        entry["art"] = json!(row.art);
        entry["translations"] = row.translations.clone();
    }
    if let Some((completed, eligible)) = row.completion {
        let rate = percentage(completed, eligible);
        let progress = if row.unlocked_at_unix.is_some() {
            100.0
        } else {
            percentage(row.progress.unwrap_or(0), row.threshold.unwrap_or(0)).unwrap_or(0.0)
        };
        entry["progressPercent"] = json!(progress);
        entry["completedPlayers"] = json!(completed);
        entry["eligiblePlayers"] = json!(eligible);
        entry["completionPercent"] = json!(rate);
        entry["rarity"] = json!(rate.map(rarity));
    }
    entry
}

fn reward_json(row: &AchievementRow) -> Value {
    match &row.reward {
        None => Value::Null,
        Some(AchievementReward::DarkMatter(amount)) => {
            json!({"type": "dark_matter", "amount": amount})
        }
        Some(AchievementReward::Booster {
            effect,
            percent,
            hours,
        }) => json!({
            "type": "booster", "effect": effect, "percent": percent, "hours": hours
        }),
    }
}

pub(super) fn badge_json(badge: &BadgeRow) -> Value {
    json!({
        "id": badge.id,
        "code": badge.code,
        "name": badge.name,
        "description": badge.description,
        "earnedAt": badge.earned_at_unix,
        "displaySlot": badge.display_slot,
    })
}

fn season_json(season: &SeasonRow) -> Value {
    json!({
        "id": season.id,
        "name": season.name,
        "description": season.description,
        "category": season.category,
        "basis": season.basis,
        "rewards": season.rewards,
        "startsAt": season.starts_at_unix,
        "endsAt": season.ends_at_unix,
        "state": season.state.as_str(),
        "isRunning": season.state == SeasonState::Running,
        "isFinal": season.ranking_is_final,
    })
}

fn standing_json(row: &SeasonStandingRow) -> Value {
    json!({
        "rank": row.rank,
        "score": row.score,
        "userId": row.player.as_ref().map(|(id, _)| id),
        "name": row.player.as_ref().map(|(_, name)| name),
        "darkMatter": row.reward_dark_matter,
        "cosmetic": row.reward_cosmetic,
    })
}

#[cfg(test)]
mod completion_tests {
    use super::*;

    #[test]
    fn rates_and_rarity_have_finite_bounds() {
        assert_eq!(percentage(0, 0), None);
        assert_eq!(percentage(2, 3), Some(66.67));
        assert_eq!(percentage(i64::MAX, i64::MAX), Some(100.0));
        assert_eq!(percentage(4, 3), Some(100.0));
        for (rate, expected) in [
            (0.0, "legendary"),
            (0.99, "legendary"),
            (1.0, "epic"),
            (5.0, "rare"),
            (15.0, "uncommon"),
            (40.0, "common"),
            (100.0, "common"),
        ] {
            assert_eq!(rarity(rate), expected);
        }
    }
}
