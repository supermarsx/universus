//! Rankings of players and alliances (RNK-004 to RNK-007).

mod cache;

use axum::extract::rejection::QueryRejection;
use axum::extract::Query;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use game_leaderboard::{Board, ScoreCategory, PAGE_SIZE};
use platform_db::{Database, RankingEntry, RankingPage, RankingQuery, Scores, StaffError};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::accounts::AccountRepository;
use crate::auth_guard::AuthUser;
use crate::authorization::{numeric_subject, rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, service_unavailable, success, Rejection};
use cache::RankingCache;

const UNAVAILABLE: &str = "Rankings are unavailable";

/// Names of players are for players only.
pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/leaderboard", ActorPolicy::Player),
    rule!("GET", "/api/leaderboard/alliances", ActorPolicy::Player),
    rule!("GET", "/api/leaderboard/global", ActorPolicy::Player),
    rule!("GET", "/api/leaderboard/history", ActorPolicy::Player),
    rule!("GET", "/api/leaderboard/players", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/leaderboard", get(players_handler))
        .route("/api/leaderboard/players", get(players_handler))
        .route("/api/leaderboard/alliances", get(alliances_handler))
        .route("/api/leaderboard/global", get(global_handler))
        .route("/api/leaderboard/history", get(history_handler))
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct RankingParameters {
    category: Option<String>,
    /// A number from 1, or `own` for the page with the caller.
    page: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HistoryParameters {
    board: Option<String>,
}

type Parameters = Result<Query<RankingParameters>, QueryRejection>;

async fn global_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(accounts): Extension<AccountRepository>,
    parameters: Parameters,
) -> Response {
    // Keep the compact universe view for existing bookmarks.
    board(View::Universe, &user.user_id, db, &accounts, parameters).await
}

fn parse(parameters: &RankingParameters) -> Result<(ScoreCategory, Option<i64>), Rejection> {
    let category = match parameters.category.as_deref() {
        None => ScoreCategory::Total,
        Some(key) => ScoreCategory::parse(key)
            .ok_or_else(|| Rejection::from(bad_request("Unknown ranking category")))?,
    };
    Ok((category, parse_page(parameters)?))
}

fn parse_page(parameters: &RankingParameters) -> Result<Option<i64>, Rejection> {
    let page = match parameters.page.as_deref() {
        None => Some(1),
        Some("own") => None,
        Some(number) => Some(
            number
                .parse::<i64>()
                .ok()
                .filter(|page| *page >= 1)
                .ok_or_else(|| Rejection::from(bad_request("Invalid page")))?,
        ),
    };
    Ok(page)
}

async fn players_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(accounts): Extension<AccountRepository>,
    parameters: Parameters,
) -> Response {
    board(
        View::Full(Board::Players),
        &user.user_id,
        db,
        &accounts,
        parameters,
    )
    .await
}

async fn alliances_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Extension(accounts): Extension<AccountRepository>,
    parameters: Parameters,
) -> Response {
    board(
        View::Full(Board::Alliances),
        &user.user_id,
        db,
        &accounts,
        parameters,
    )
    .await
}

enum View {
    Universe,
    Full(Board),
}

async fn board(
    view: View,
    subject: &str,
    db: Option<Database>,
    accounts: &AccountRepository,
    parameters: Parameters,
) -> Response {
    let Ok(Query(parameters)) = parameters else {
        return bad_request("Invalid ranking parameters");
    };
    let (board, scope) = match view {
        View::Universe => (Board::Players, "universe"),
        View::Full(board) => (board, board.key()),
    };
    if matches!(view, View::Full(Board::Players))
        && matches!(parameters.category.as_deref(), Some("honor" | "bandit"))
    {
        let page = match parse_page(&parameters) {
            Ok(page) => page,
            Err(refused) => return refused.into_response(),
        };
        let (database, viewer, _) = match player(subject, db).await {
            Ok(player) => player,
            Err(refused) => return refused.into_response(),
        };
        return match database
            .honor_board(
                viewer,
                parameters.category.as_deref() == Some("bandit"),
                page,
            )
            .await
        {
            Ok(answer) => success(answer),
            Err(error) => unavailable("honor", &error).into_response(),
        };
    }
    let (category, page) = match ranking(board, subject, db.clone(), accounts, &parameters).await {
        Ok(answer) => answer,
        Err(refused) => return refused.into_response(),
    };
    let entries = page
        .entries
        .iter()
        .map(|entry| match view {
            View::Full(_) => entry_json(entry, board, category),
            View::Universe => with_staff_badge(
                json!({
                    "rank": entry.rank,
                    "name": entry.name,
                    "avatar": entry.avatar,
                    "points": entry.scores.get(category),
                }),
                entry.staff_badge.as_deref(),
            ),
        })
        .collect::<Vec<_>>();
    let mut payload = json!({
        "scope": scope,
        "category": category.key(),
        "page": page.page,
        "pageSize": PAGE_SIZE,
        "pages": (page.total + PAGE_SIZE - 1) / PAGE_SIZE,
        "total": page.total,
        "ownRank": page.own_rank,
        "entries": entries,
    });
    if let Some(database) = &db {
        payload["honorEnabled"] = match database.honor_enabled(subject).await {
            Ok(enabled) => json!(enabled),
            Err(error) => return unavailable("honor policy", &error).into_response(),
        };
    }
    // This comparison includes unranked players. Resolve only the authenticated
    // subject and never put that result into the shared ordering cache.
    if let (Board::Players, Some(database)) = (board, db) {
        payload["personalPosition"] = match database.personal_ranking(subject, category).await {
            Ok(Some((rank, total))) => json!({ "rank": rank, "total": total }),
            Ok(None) => Value::Null,
            Err(error) => return unavailable("personal ranking", &error).into_response(),
        };
    }
    success(payload)
}

/// The page that the parameters ask for, in the universe of the caller.
pub(super) async fn ranking(
    board: Board,
    subject: &str,
    db: Option<Database>,
    accounts: &AccountRepository,
    parameters: &RankingParameters,
) -> Result<(ScoreCategory, RankingPage), Rejection> {
    let (category, page) = parse(parameters)?;
    let (database, viewer, universe_id) = player(subject, db).await?;
    let query = RankingQuery {
        universe_id,
        board,
        category,
        page,
        page_size: PAGE_SIZE,
        viewer: Some(viewer),
    };
    let shard_id = accounts.shard().map_or("", |shard| shard.shard_id());
    let answer = match RankingCache::from_environment() {
        Some(cache) => cache.page(&database, shard_id, &query).await,
        None => database.ranking_page(&query).await,
    };
    answer
        .map(|page| (category, page))
        .map_err(|error| unavailable("ranking", &error))
}

/// Database, number and universe of the caller. The universe comes from the
/// account: after a merge a token may still name the old one.
pub(super) async fn player(
    subject: &str,
    db: Option<Database>,
) -> Result<(Database, i32, i64), Rejection> {
    let database = db.ok_or_else(|| Rejection::from(service_unavailable(UNAVAILABLE)))?;
    let user_id = i32::try_from(numeric_subject(subject))
        .map_err(|_| Rejection::from(not_found("No account")))?;
    match database.player_universe(user_id).await {
        Ok(universe_id) => Ok((database, user_id, universe_id)),
        Err(StaffError::NotFound) => Err(Rejection::from(not_found("No account"))),
        Err(error) => Err(unavailable("account", &format!("{error:?}"))),
    }
}

pub(super) fn unavailable(what: &str, error: &str) -> Rejection {
    tracing::error!(%error, what, "database request failed");
    Rejection::from(service_unavailable(UNAVAILABLE))
}

pub(super) fn scores_json(scores: &Scores) -> Value {
    json!({
        "total": scores.total,
        "economy": scores.economy,
        "research": scores.research,
        "military": scores.military,
    })
}

/// One value for each category, for example the ranks.
pub(super) fn by_category<T: Into<Value> + Copy>(values: &[T; 4]) -> Value {
    ScoreCategory::ALL
        .iter()
        .zip(values)
        .map(|(category, value)| (category.key().to_string(), (*value).into()))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

pub(super) fn with_staff_badge(mut value: Value, badge: Option<&str>) -> Value {
    if let Some(badge) = badge {
        value["staffBadge"] = json!(badge);
    }
    value
}

fn entry_json(entry: &RankingEntry, board: Board, category: ScoreCategory) -> Value {
    let mut json = json!({
        "rank": entry.rank,
        "id": entry.id,
        "name": entry.name,
        "points": entry.scores.get(category),
        "scores": scores_json(&entry.scores),
        "previousRank": entry.previous_rank,
    });
    let alliance_tag = entry.alliance.as_ref().map(|(_, tag)| tag);
    match board {
        Board::Players => {
            json["avatar"] = json!(entry.avatar);
            json["allianceId"] = json!(entry.alliance.as_ref().map(|(id, _)| id));
            json["allianceTag"] = json!(alliance_tag);
            json["onVacation"] = json!(entry.on_vacation);
        }
        Board::Alliances => {
            json["tag"] = json!(alliance_tag);
            json["members"] = json!(entry.members);
        }
    }
    with_staff_badge(json, entry.staff_badge.as_deref())
}

/// The caller's own history, or with `board=alliances` that of their alliance.
async fn history_handler(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Query(parameters): Query<HistoryParameters>,
) -> Response {
    let board = match parameters.board.as_deref() {
        None | Some("players") => Board::Players,
        Some("alliances") => Board::Alliances,
        Some(_) => return bad_request("Unknown board"),
    };
    let (database, viewer, universe_id) = match player(&user.user_id, db).await {
        Ok(found) => found,
        Err(refused) => return refused.into_response(),
    };
    let query = RankingQuery {
        universe_id,
        board,
        category: ScoreCategory::Total,
        page: None,
        page_size: PAGE_SIZE,
        viewer: Some(viewer),
    };
    let days = match database.own_ranking_id(&query).await {
        Ok(Some(id)) => database.ranking_history(board, id).await,
        Ok(None) => Ok(Vec::new()),
        Err(error) => Err(error),
    };
    match days {
        Ok(days) => success(json!({
            "scope": board.key(),
            "days": days
                .iter()
                .map(|day| json!({
                    "day": day.day,
                    "scores": scores_json(&day.scores),
                    "ranks": by_category(&day.ranks),
                }))
                .collect::<Vec<_>>(),
        })),
        Err(error) => unavailable("ranking history", &error).into_response(),
    }
}
