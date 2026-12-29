//! The own account and what players see of each other (RNK-009).

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use game_leaderboard::Board;
use platform_db::{Database, PlayerProfileRow, PlayerStanding};
use serde_json::{json, Value};

use super::leaderboard::{
    by_category, player, ranking, scores_json, unavailable, with_staff_badge, RankingParameters,
};
use crate::accounts::AccountRepository;
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, success};

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/users/leaderboard", ActorPolicy::Player),
    rule!("GET", "/api/users/me", ActorPolicy::Player),
    rule!("POST", "/api/users/me/interaction", ActorPolicy::Player),
    rule!("POST", "/api/users/me/quick-start", ActorPolicy::Player),
    rule!("PUT", "/api/users/me/bio", ActorPolicy::Player),
    rule!(
        "PUT",
        "/api/users/me/profile-visibility",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/users/:user_id/profile-view",
        ActorPolicy::Player
    ),
    rule!(
        "GET",
        "/api/users/:user_id/relationships",
        ActorPolicy::Player
    ),
    rule!(
        "PUT",
        "/api/users/:user_id/relationships",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/users/:user_id/profile", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/users/me", get(me_handler))
        .route("/api/users/me/interaction", post(interaction))
        .route("/api/users/me/quick-start", post(finish_guide))
        .route("/api/users/me/bio", put(bio_handler))
        .route("/api/users/me/profile-visibility", put(save_visibility))
        .route("/api/users/:user_id/profile-view", post(record_visit))
        .route(
            "/api/users/:user_id/relationships",
            get(relationships).put(change_relationship),
        )
        .route("/api/users/leaderboard", get(leaderboard_handler))
        .route("/api/users/:user_id/profile", get(profile_handler))
}

async fn interaction(
    AuthUser(actor): AuthUser,
    Extension(claims): Extension<platform_auth::Claims>,
    Extension(db): Extension<Option<Database>>,
) -> Response {
    let (Some(db), Some(sid), Ok(user)) = (db, claims.sid.as_deref(), actor.user_id.parse::<i32>())
    else {
        return bad_request("Game session required");
    };
    if super::staff_view::is_view(&claims) || claims.purpose != "access" {
        return bad_request("Game session required");
    }
    match db.record_player_input(user, sid).await {
        Ok(()) => success(json!({})),
        Err(error) => unavailable("account", &error).into_response(),
    }
}

async fn finish_guide(
    AuthUser(actor): AuthUser,
    Extension(db): Extension<Option<Database>>,
) -> Response {
    if actor.email.is_none() {
        return bad_request("Read-only session");
    }
    let (database, viewer, _) = match player(&actor.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    match database.mark_quick_start_seen(viewer).await {
        Ok(()) => success(json!({"seen":true})),
        Err(error) => unavailable("account", &error).into_response(),
    }
}

async fn me_handler(
    AuthUser(actor): AuthUser,
    Extension(db): Extension<Option<Database>>,
) -> Response {
    let (database, user_id, _) = match player(&actor.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    let account = match database.own_account(user_id).await {
        Ok(Some(account)) => account,
        Ok(None) => return not_found("No account"),
        Err(error) => return unavailable("account", &error).into_response(),
    };
    let standing = match database.player_standing(user_id).await {
        Ok(standing) => standing.unwrap_or_default(),
        Err(error) => return unavailable("standing", &error).into_response(),
    };
    // A token without an address is that of staff who look at the game as this
    // player. They do not get to see it.
    let email = actor.email.as_ref().map(|_| &account.email);
    let is_admin = matches!(
        actor.role.to_ascii_lowercase().as_str(),
        "admin" | "superadmin"
    );
    // The web client unwraps data. Keep both identity aliases and the legacy
    // top-level response consistent for permissions and display preferences.
    let mut identity = json!({
        "id": account.id,
        "universeId": account.universe_id,
        "galaxyShape": account.galaxy_shape,
        "badgeVisibility": account.badge_visibility,
        "combatStyles": account.combat_styles,
        "visualStyles": account.visual_styles,
        "username": account.username,
        "avatar": account.avatar,
        "email": email,
        "role": actor.role,
        "is_admin": is_admin,
        "dark_matter": account.dark_matter,
    });
    if actor.email.is_some() {
        identity["quickStart"] = account.quick_start;
    }
    if actor.email.is_some() && (account.can_review_player || account.can_review_chat) {
        identity["reviewTools"] = json!({
            "mode": account.review_mode,
            "player": account.can_review_player,
            "chat": account.can_review_chat,
        });
    }
    let mut answer = json!({
        "id": account.id,
        "universeId": account.universe_id,
        "galaxyShape": account.galaxy_shape,
        "badgeVisibility": account.badge_visibility,
        "combatStyles": account.combat_styles,
        "visualStyles": account.visual_styles,
        "username": account.username,
        "avatar": account.avatar,
        "email": email,
        "role": actor.role,
        "isAdmin": is_admin,
        "isAdminUser": is_admin,
        "darkMatter": account.dark_matter,
        "darkMatterBalance": account.dark_matter,
        "research": account.research,
        "user": identity,
        "data": identity,
    });
    if let Some(guide) = identity.get("quickStart") {
        answer["quickStart"] = guide.clone();
    }
    if let Some(tools) = identity.get("reviewTools") {
        answer["reviewTools"] = tools.clone();
    }
    add_standing(&mut answer, &standing);
    Json(answer).into_response()
}

fn add_standing(answer: &mut Value, standing: &PlayerStanding) {
    answer["scores"] = scores_json(&standing.scores);
    answer["ranks"] = by_category(&standing.ranks);
}

/// The first page of the players, as older clients read it.
async fn leaderboard_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(accounts): Extension<AccountRepository>,
    parameters: Result<Query<RankingParameters>, QueryRejection>,
) -> Response {
    let Ok(Query(parameters)) = parameters else {
        return bad_request("Invalid ranking parameters");
    };
    match ranking(Board::Players, &user.user_id, db, &accounts, &parameters).await {
        Ok((_, page)) => Json(
            page.entries
                .iter()
                .map(|entry| {
                    let scores = &entry.scores;
                    with_staff_badge(
                        json!({
                            "id": entry.id,
                            "rank": entry.rank,
                            "username": entry.name,
                            "avatar": entry.avatar,
                            "total_score": scores.total,
                            "economy_score": scores.economy,
                            "research_score": scores.research,
                            "military_score": scores.military,
                            "total_score_value": scores.total,
                            "economy_score_value": scores.economy,
                            "research_score_value": scores.research,
                            "military_score_value": scores.military,
                        }),
                        entry.staff_badge.as_deref(),
                    )
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(refused) => refused.into_response(),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BioInput {
    bio: String,
    flag: Option<String>,
}

async fn bio_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    payload: Result<Json<BioInput>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid request body");
    };
    let (database, viewer, _) = match player(&user.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    match database
        .update_player_bio(viewer, &input.bio, input.flag.as_deref())
        .await
    {
        Ok(Ok(bio)) => success(json!({ "bio": bio })),
        Ok(Err(reason)) => bad_request(&reason),
        Err(error) => unavailable("profile", &error).into_response(),
    }
}

async fn relationships(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(claims): Extension<platform_auth::Claims>,
    Path(wanted): Path<i32>,
) -> Response {
    if super::staff_view::is_view(&claims) {
        return not_found("No such player");
    }
    let (database, viewer, universe) = match player(&user.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    match database
        .player_relationships(viewer, wanted, universe)
        .await
    {
        Ok(Some(data)) => {
            let mut response = success(data);
            response.headers_mut().insert(
                axum::http::header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("private, no-store"),
            );
            response
        }
        Ok(None) => not_found("No such player"),
        Err(error) => unavailable("relationships", &error).into_response(),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RelationshipInput {
    action: String,
    revision: Option<i32>,
}

async fn change_relationship(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(claims): Extension<platform_auth::Claims>,
    Path(wanted): Path<i32>,
    payload: Result<Json<RelationshipInput>, JsonRejection>,
) -> Response {
    if super::staff_view::is_view(&claims) {
        return not_found("No such player");
    }
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid request body");
    };
    let (database, viewer, universe) = match player(&user.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    match database
        .change_player_relationship(viewer, wanted, universe, &input.action, input.revision)
        .await
    {
        Ok(true) => success(json!({})),
        Ok(false) => bad_request("Relationship unavailable"),
        Err(error) => unavailable("relationships", &error).into_response(),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ProfileVisibility {
    view_visibility: String,
    show_relationships: bool,
}

async fn save_visibility(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(claims): Extension<platform_auth::Claims>,
    payload: Result<Json<ProfileVisibility>, JsonRejection>,
) -> Response {
    if super::staff_view::is_view(&claims) || claims.purpose != "access" {
        return bad_request("Game session required");
    }
    let Ok(Json(settings)) = payload else {
        return bad_request("Invalid profile visibility");
    };
    let (database, viewer, universe) = match player(&user.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    match database
        .set_profile_visibility(
            viewer,
            universe,
            &settings.view_visibility,
            settings.show_relationships,
        )
        .await
    {
        Ok(true) => success(json!({})),
        Ok(false) => bad_request("Invalid profile visibility"),
        Err(error) => unavailable("profile visibility", &error).into_response(),
    }
}

// A profile GET can be prefetched or used for a small player card.
// Only the full player page posts this signal after it finishes rendering.
async fn record_visit(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(claims): Extension<platform_auth::Claims>,
    Path(wanted): Path<i32>,
) -> Response {
    if super::staff_view::is_view(&claims) || claims.purpose != "access" {
        return bad_request("Game session required");
    }
    let (database, viewer, universe) = match player(&user.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    if viewer == wanted || user.universe_id != Some(universe) {
        return success(json!({}));
    }
    // A uniform reply reveals neither the owner's settings nor a block.
    match database
        .record_profile_visit(viewer, wanted, universe)
        .await
    {
        Ok(()) => success(json!({})),
        Err(error) => unavailable("profile visit", &error).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct ProfileQuery {
    #[serde(default)]
    intel: bool,
}

async fn profile_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Path(wanted): Path<String>,
    Extension(claims): Extension<platform_auth::Claims>,
    parameters: Result<Query<ProfileQuery>, QueryRejection>,
) -> Response {
    let Ok(wanted) = wanted.parse::<i32>() else {
        return bad_request("Invalid user id");
    };
    let (database, viewer, universe_id) = match player(&user.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    let Ok(Query(query)) = parameters else {
        return bad_request("Invalid profile parameters");
    };
    // A staff view may see public profiles, never the player's reports.
    let include = query.intel
        && !super::staff_view::is_view(&claims)
        && user.universe_id == Some(universe_id);
    match database
        .player_profile_for_viewer(universe_id, wanted, viewer, include)
        .await
    {
        Ok(Some((profile, reports))) => {
            let mut answer = profile_json(&profile);
            if !super::staff_view::is_view(&claims) && user.universe_id == Some(universe_id) {
                match database
                    .profile_visibility(viewer, wanted, universe_id)
                    .await
                {
                    Ok(Value::Object(fields)) => {
                        if let Some(object) = answer.as_object_mut() {
                            object.extend(fields);
                        }
                    }
                    Ok(_) => {}
                    Err(error) => return unavailable("profile visibility", &error).into_response(),
                }
            }
            if query.intel {
                answer["spyReports"] = Value::Array(reports);
            }
            let mut response = success(answer);
            response.headers_mut().insert(
                axum::http::header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("private, no-store"),
            );
            response
        }
        // The same for every reason, so that it tells nothing.
        Ok(None) => not_found("No such player"),
        Err(error) => unavailable("profile", &error).into_response(),
    }
}

fn profile_json(profile: &PlayerProfileRow) -> Value {
    let mut answer = json!({
        "id": profile.id,
        "username": profile.username,
        "bio": profile.bio,
        "avatar": profile.avatar,
        "alliance": profile
            .alliance
            .as_ref()
            .map(|(id, tag, name)| json!({"id": id, "tag": tag, "name": name})),
        "onVacation": profile.on_vacation,
        "achievementPoints": profile.achievement_points,
        "achievementsEarned": profile.achievements_earned,
        "recentAchievements":profile.recent_achievements,
        "badges": profile.badges.iter().map(|badge| json!({
            "id": badge.id, "code": badge.code, "name": badge.name,
            "description": badge.description, "displaySlot": badge.display_slot
        })).collect::<Vec<_>>(),
    });
    if let Some(flag) = &profile.profile_flag {
        answer["flag"] = json!(flag);
    }
    add_standing(&mut answer, &profile.standing);
    with_staff_badge(answer, profile.staff_badge.as_deref())
}
