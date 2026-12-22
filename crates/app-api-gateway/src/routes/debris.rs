//! Debris fields of the caller's universe, read only (DEB-005).
//!
//! Debris comes from destroyed ships and is collected by recyclers on a harvest
//! mission (DEB-001, DEB-003). No request creates or claims it.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use game_galaxy::{validate_coordinates, Coordinates};
use platform_db::{Database, DebrisFieldRow, DebrisFilter, MAX_DEBRIS_PAGE};
use serde::{Deserialize, Serialize};

use super::galaxy::{answer, map_fault, MapReader};
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, success, Rejection};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DebrisField {
    id: i32,
    galaxy: i32,
    system: i32,
    position: i32,
    metal: i64,
    crystal: i64,
    deuterium: i64,
}

impl From<DebrisFieldRow> for DebrisField {
    fn from(row: DebrisFieldRow) -> Self {
        Self {
            id: row.id,
            galaxy: row.galaxy,
            system: row.system,
            position: row.position,
            metal: row.metal,
            crystal: row.crystal,
            deuterium: row.deuterium,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DebrisStats {
    tracked_fields: i64,
    total_metal: i64,
    total_crystal: i64,
    total_deuterium: i64,
}

/// `after` is the coordinate of the last field of the page before, as `1:2:3`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DebrisSearch {
    galaxy: Option<i32>,
    system: Option<i32>,
    after: Option<String>,
    limit: Option<i64>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/debris", ActorPolicy::Player),
    rule!("GET", "/api/debris/:id", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/debris/location/:galaxy/:system/:position",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/debris/search", ActorPolicy::Player),
    rule!("GET", "/api/debris/system/stats", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/debris", get(list_debris_handler))
        .route("/api/debris/system/stats", get(debris_stats_handler))
        .route("/api/debris/search", post(search_debris_handler))
        .route("/api/debris/:id", get(debris_by_id_handler))
        .route(
            "/api/debris/location/:galaxy/:system/:position",
            get(location_debris_handler),
        )
}

async fn list_debris_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Query(search): Query<DebrisSearch>,
) -> Response {
    answer(search_debris(database, &user, search).await)
}

async fn search_debris_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    payload: Result<Json<DebrisSearch>, JsonRejection>,
) -> Response {
    match payload {
        Ok(Json(search)) => answer(search_debris(database, &user, search).await),
        Err(error) => bad_request(&error.to_string()),
    }
}

async fn search_debris(
    database: Option<Database>,
    user: &platform_auth::AuthUser,
    search: DebrisSearch,
) -> Result<Response, Rejection> {
    let limit = search.limit.unwrap_or(MAX_DEBRIS_PAGE);
    if !(1..=MAX_DEBRIS_PAGE).contains(&limit) {
        return Err(bad_request(&format!("limit must be between 1 and {MAX_DEBRIS_PAGE}")).into());
    }
    let after = match search.after.as_deref() {
        Some(text) => {
            Some(parse_coordinates(text).ok_or_else(|| bad_request("after must be like 1:2:3"))?)
        }
        None => None,
    };
    let map = MapReader::new(database, user).await?;
    validate_coordinates(
        Coordinates::new(search.galaxy.unwrap_or(1), search.system.unwrap_or(1), 1),
        &map.bounds,
    )
    .map_err(|error| bad_request(&error.to_string()))?;
    let filter = DebrisFilter {
        galaxy: search.galaxy,
        system: search.system,
        ..DebrisFilter::default()
    };
    fields(&map, filter, after, limit).await.map(success)
}

fn parse_coordinates(text: &str) -> Option<(i32, i32, i32)> {
    let mut numbers = text.split(':').map(|number| number.parse::<i32>().ok());
    let found = (numbers.next()??, numbers.next()??, numbers.next()??);
    numbers.next().is_none().then_some(found)
}

async fn location_debris_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path((galaxy, system, position)): Path<(i32, i32, i32)>,
) -> Response {
    answer(
        async {
            let map = MapReader::new(database, &user).await?;
            validate_coordinates(Coordinates::new(galaxy, system, position), &map.bounds)
                .map_err(|error| bad_request(&error.to_string()))?;
            let filter = DebrisFilter {
                galaxy: Some(galaxy),
                system: Some(system),
                position: Some(position),
                ..DebrisFilter::default()
            };
            fields(&map, filter, None, 1).await.map(success)
        }
        .await,
    )
}

async fn debris_by_id_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Response {
    answer(
        async {
            let map = MapReader::new(database, &user).await?;
            let filter = DebrisFilter {
                id: Some(id),
                ..DebrisFilter::default()
            };
            let field = fields(&map, filter, None, 1).await?.pop();
            Ok(field.map_or_else(|| not_found("Debris field not found"), success))
        }
        .await,
    )
}

async fn debris_stats_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
) -> Response {
    answer(
        async {
            let map = MapReader::new(database, &user).await?;
            let totals = map
                .database
                .debris_totals(map.universe_id)
                .await
                .map_err(map_fault)?;
            Ok(success(DebrisStats {
                tracked_fields: totals.fields,
                total_metal: totals.metal,
                total_crystal: totals.crystal,
                total_deuterium: totals.deuterium,
            }))
        }
        .await,
    )
}

async fn fields(
    map: &MapReader,
    filter: DebrisFilter,
    after: Option<(i32, i32, i32)>,
    limit: i64,
) -> Result<Vec<DebrisField>, Rejection> {
    let rows = map
        .database
        .debris_fields(map.universe_id, filter, after, limit)
        .await
        .map_err(map_fault)?;
    Ok(rows.into_iter().map(DebrisField::from).collect())
}
