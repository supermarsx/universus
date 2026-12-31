//! The catalogue of achievements, seasons and the nightly check of scores
//! (ACH-008, ACH-011, RNK-010).

use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{get, patch, post};
use axum::{Extension, Json, Router};
use game_leaderboard::{ScoreCategory, SeasonBasis, SeasonReward};
use platform_auth::Permission;
use platform_db::{
    AchievementChange, AchievementReward, GameRewardChange, RewardChange, SeasonInput, StaffChange,
    StaffError,
};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{change, Nothing};
use crate::response::{ok, staff_error};
use crate::state::AppState;

const READ: AdminPolicy = AdminPolicy::requires(Permission::GameEvents);
const MANAGE: AdminPolicy = AdminPolicy::destructive(Permission::GameEvents);
const MONITOR: AdminPolicy = AdminPolicy::requires(Permission::MonitoringRead);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/events", READ),
    RoutePolicy::new("POST", "/api/admin/events", MANAGE),
    RoutePolicy::new("POST", "/api/admin/events/:id/cancel", MANAGE),
    RoutePolicy::new("POST", "/api/admin/events/:id/enabled", MANAGE),
    RoutePolicy::new("GET", "/api/admin/achievements", READ),
    RoutePolicy::new("PATCH", "/api/admin/achievements", MANAGE),
    RoutePolicy::new("PATCH", "/api/admin/achievements/:id", MANAGE),
    RoutePolicy::new("GET", "/api/admin/seasons/:universe_id", READ),
    RoutePolicy::new("POST", "/api/admin/seasons/:universe_id", MANAGE),
    RoutePolicy::new("POST", "/api/admin/seasons/:universe_id/:id/cancel", MANAGE),
    RoutePolicy::new("GET", "/api/admin/score-checks/:universe_id", MONITOR),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/events", get(list_events).post(create_event))
        .route("/api/admin/events/:id/cancel", post(cancel_event))
        .route("/api/admin/events/:id/enabled", post(set_event_enabled))
        .route(
            "/api/admin/achievements",
            get(catalogue).patch(activate_achievements),
        )
        .route("/api/admin/achievements/:id", patch(change_achievement))
        .route(
            "/api/admin/seasons/:universe_id",
            get(seasons).post(create_season),
        )
        .route(
            "/api/admin/seasons/:universe_id/:id/cancel",
            post(cancel_season),
        )
        .route("/api/admin/score-checks/:universe_id", get(score_checks))
}

fn answer(result: Result<Value, StaffError>) -> Response {
    match result {
        Ok(data) => ok(data),
        Err(refused) => staff_error(refused),
    }
}

pub(crate) fn reward_json(reward: &AchievementReward) -> Value {
    match reward {
        AchievementReward::DarkMatter(amount) => json!({"type": "darkMatter", "amount": amount}),
        AchievementReward::Booster {
            effect,
            percent,
            hours,
        } => json!({"type": "booster", "effect": effect, "percent": percent, "hours": hours}),
    }
}

async fn catalogue(State(state): State<AppState>) -> Response {
    answer(
        state
            .database
            .achievement_catalogue_for_staff()
            .await
            .map_err(StaffError::Database)
            .map(|rows| {
                json!({"achievements": rows
                    .iter()
                    .map(|row| json!({
                        "id": row.id,
                        "code": row.code,
                        "name": row.name,
                        "description": row.description,
                        "translations": row.translations,
                        "art": row.art,
                        "category": row.category,
                        "tier": row.tier,
                        "points": row.points,
                        "secret": row.is_secret,
                        "active": row.is_active,
                        "statistic": row.statistic,
                        "threshold": row.threshold,
                        "badge": row.badge_code,
                        "reward": row.reward.as_ref().map(reward_json),
                    }))
                    .collect::<Vec<_>>()})
            }),
    )
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum RewardBody {
    DarkMatter {
        amount: i32,
    },
    Booster {
        effect: String,
        percent: i32,
        hours: i32,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeBody {
    name: Option<String>,
    description: Option<String>,
    translations: Option<Value>,
    art: Option<String>,
    secret: Option<bool>,
    threshold: Option<i64>,
    active: Option<bool>,
    points: Option<i32>,
    /// `null` takes the reward away; without the field it stays.
    #[serde(default, deserialize_with = "present")]
    reward: Option<Option<RewardBody>>,
}

fn present<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<RewardBody>>, D::Error> {
    Option::deserialize(value).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchBody {
    ids: Vec<i32>,
    active: bool,
}

async fn activate_achievements(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    answer(
        change(&state.database, &staff.actor, body, |body: BatchBody| {
            Ok(StaffChange::Reward(
                GameRewardChange::SetAchievementsActive {
                    ids: body.ids,
                    active: body.active,
                },
            ))
        })
        .await,
    )
}

async fn change_achievement(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    answer(
        async {
            change(&state.database, &staff.actor, body, |body: ChangeBody| {
                Ok(StaffChange::Reward(GameRewardChange::Achievement {
                    id,
                    change: AchievementChange {
                        name: body.name,
                        description: body.description,
                        translations: body.translations,
                        art: body.art,
                        secret: body.secret,
                        threshold: body.threshold,
                        is_active: body.active,
                        points: body.points,
                        reward: match body.reward {
                            None => RewardChange::Keep,
                            Some(None) => RewardChange::TakeAway,
                            Some(Some(RewardBody::DarkMatter { amount })) => {
                                RewardChange::Set(AchievementReward::DarkMatter(amount))
                            }
                            Some(Some(RewardBody::Booster {
                                effect,
                                percent,
                                hours,
                            })) => RewardChange::Set(AchievementReward::Booster {
                                effect,
                                percent,
                                hours,
                            }),
                        },
                    },
                }))
            })
            .await
        }
        .await,
    )
}

fn check_universe(
    staff: &Staff,
    permission: Permission,
    universe_id: i64,
) -> Result<(), StaffError> {
    if staff.access.allows_in(permission, universe_id) {
        Ok(())
    } else {
        Err(StaffError::PermissionDenied)
    }
}

async fn seasons(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(universe_id): Path<i64>,
) -> Response {
    answer(
        async {
            check_universe(&staff, Permission::GameEvents, universe_id)?;
            let seasons = state
                .database
                .seasons(universe_id, true)
                .await
                .map_err(StaffError::Database)?;
            let cosmetics = state
                .database
                .season_cosmetics()
                .await
                .map_err(StaffError::Database)?;
            Ok(json!({"cosmetics": cosmetics, "seasons": seasons
                .iter()
                .map(|season| json!({
                    "id": season.id,
                    "name": season.name,
                    "description": season.description,
                    "category": season.category,
                    "basis": season.basis,
                    "rewards": season.rewards,
                    "startsAtUnix": season.starts_at_unix,
                    "endsAtUnix": season.ends_at_unix,
                    "state": season.state.as_str(),
                    "final": season.ranking_is_final,
                }))
                .collect::<Vec<_>>()}))
        }
        .await,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SeasonBody {
    name: String,
    #[serde(default)]
    description: String,
    category: ScoreCategory,
    #[serde(default)]
    basis: SeasonBasis,
    rewards: Vec<SeasonReward>,
    starts_at_unix: i64,
    ends_at_unix: i64,
}

async fn create_season(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(universe_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    answer(
        async {
            change(&state.database, &staff.actor, body, |body: SeasonBody| {
                Ok(StaffChange::Reward(GameRewardChange::CreateSeason(
                    SeasonInput {
                        universe_id,
                        name: body.name,
                        description: body.description,
                        category: body.category,
                        basis: body.basis,
                        rewards: body.rewards,
                        starts_at_unix: body.starts_at_unix,
                        ends_at_unix: body.ends_at_unix,
                    },
                )))
            })
            .await
        }
        .await,
    )
}

async fn cancel_season(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path((universe_id, id)): Path<(i64, i32)>,
    Json(body): Json<Value>,
) -> Response {
    answer(
        async {
            change(&state.database, &staff.actor, body, |_: Nothing| {
                Ok(StaffChange::Reward(GameRewardChange::CancelSeason {
                    universe_id,
                    season_id: id,
                }))
            })
            .await
        }
        .await,
    )
}

/// The checks of the last month, and what the latest found in this universe.
async fn score_checks(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(universe_id): Path<i64>,
) -> Response {
    answer(
        async {
            check_universe(&staff, Permission::MonitoringRead, universe_id)?;
            let checks = state
                .database
                .score_checks()
                .await
                .map_err(StaffError::Database)?;
            let differences = state
                .database
                .latest_score_differences(universe_id)
                .await
                .map_err(StaffError::Database)?;
            Ok(json!({
                "checks": checks
                    .iter()
                    .map(|check| json!({
                        "day": check.checked_on,
                        "finishedAtUnix": check.finished_at_unix,
                        "players": check.players,
                        "differences": check.differences,
                    }))
                    .collect::<Vec<_>>(),
                "differences": differences
                    .iter()
                    .map(|found| json!({
                        "userId": found.user_id,
                        "category": found.category,
                        "storedResources": found.stored,
                        "recountedResources": found.recounted,
                    }))
                    .collect::<Vec<_>>(),
            }))
        }
        .await,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EventScope {
    universe_id: i64,
}

pub(crate) fn check_event_scope(staff: &Staff, universe_id: i64) -> Result<(), StaffError> {
    check_universe(staff, Permission::GameEvents, universe_id)?;
    check_universe(staff, Permission::AdminManage, universe_id)
}

async fn list_events(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(scope): Query<EventScope>,
) -> Response {
    answer(
        async {
            check_event_scope(&staff, scope.universe_id)?;
            Ok(json!({"events":state.database.timed_events_for_staff(scope.universe_id).await?}))
        }
        .await,
    )
}

async fn create_event(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    answer(
        change(
            &state.database,
            &staff.actor,
            body,
            |input: platform_db::TimedPlayerEvent| {
                check_event_scope(&staff, input.universe_id)?;
                if input
                    .rule_overrides
                    .as_ref()
                    .is_some_and(|rules| !rules.is_empty())
                {
                    check_universe(&staff, Permission::GameConfig, input.universe_id)?;
                }
                Ok(StaffChange::Reward(GameRewardChange::CreateEvent(input)))
            },
        )
        .await,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EventSwitch {
    universe_id: i64,
    enabled: bool,
}

async fn set_event_enabled(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    answer(
        change(&state.database, &staff.actor, body, |input: EventSwitch| {
            check_event_scope(&staff, input.universe_id)?;
            Ok(StaffChange::Reward(GameRewardChange::SetEventEnabled {
                universe_id: input.universe_id,
                id,
                enabled: input.enabled,
                revision: None,
            }))
        })
        .await,
    )
}

async fn cancel_event(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    answer(
        change(&state.database, &staff.actor, body, |scope: EventScope| {
            check_event_scope(&staff, scope.universe_id)?;
            Ok(StaffChange::Reward(GameRewardChange::CancelEvent {
                universe_id: scope.universe_id,
                id,
            }))
        })
        .await,
    )
}
