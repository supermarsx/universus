use axum::extract::Path;
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router};
use game_galaxy::{validate_coordinates, validate_system, Coordinates, GalaxyConfig, Star};
use platform_db::{Database, GalaxySlotRow};
use serde::Serialize;

use super::planet_images::{Pictures, PublicPictures, Subject};
use super::universe::check_universe_is_playable;
use crate::accounts::AccountRepository;
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, service_unavailable, success, unauthorized, Rejection};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GalaxyOverview {
    galaxy: i32,
    systems: i32,
    planets: i64,
    players: i64,
    /// The letter of the star of every system, in the order of the systems.
    stars: String,
}

/// The sun of a system. It follows from the coordinates and is no secret.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StarView {
    letter: char,
    kelvin: u32,
    /// In radii of our sun.
    radius: f64,
    /// Distance of every position in astronomical units.
    orbits: Vec<f64>,
}

impl StarView {
    fn new(star: Star, positions: i32) -> Self {
        Self {
            letter: star.class.letter(),
            kelvin: star.kelvin,
            radius: f64::from(star.radius) / 1_000.0,
            orbits: (1..=positions)
                .map(|position| (star.orbit(position) * 1_000.0).round() / 1_000.0)
                .collect(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MoonView {
    name: String,
    diameter: i32,
    #[serde(flatten)]
    pictures: Option<PublicPictures>,
}

/// What everyone in the universe may know about a position. Stocks, units and
/// activity are for espionage, not for the map.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemSlot {
    position: i32,
    /// `empty`, `active` or `vacation`.
    status: &'static str,
    planet_name: Option<String>,
    #[serde(flatten)]
    pictures: Option<PublicPictures>,
    occupant: Option<String>,
    player_id: Option<i32>,
    alliance_tag: Option<String>,
    is_own: bool,
    is_vacation: bool,
    moon: Option<MoonView>,
    debris_metal: i64,
    debris_crystal: i64,
    debris_deuterium: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemView {
    galaxy: i32,
    system: i32,
    /// Highest position a planet can have here.
    positions: i32,
    star: StarView,
    /// Only positions that hold a planet or debris.
    slots: Vec<SystemSlot>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/galaxy", ActorPolicy::Player),
    rule!("GET", "/api/galaxy/colonies", ActorPolicy::Player),
    rule!("GET", "/api/galaxy/:galaxy/:system", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/galaxy/:galaxy/:system/:position",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/galaxy", get(galaxy_overview_handler))
        .route("/api/galaxy/colonies", get(colony_handler))
        .route("/api/galaxy/:galaxy/:system", get(system_view_handler))
        .route(
            "/api/galaxy/:galaxy/:system/:position",
            get(position_view_handler),
        )
}

/// The database, the signed-in player and the universe of the token. No route
/// of the map takes a universe from the request.
pub(super) struct MapReader {
    pub(super) database: Database,
    pub(super) universe_id: i64,
    pub(super) player_id: i32,
    pub(super) bounds: GalaxyConfig,
}

impl MapReader {
    pub(super) async fn new(
        database: Option<Database>,
        user: &platform_auth::AuthUser,
    ) -> Result<Self, Rejection> {
        let database = database.ok_or_else(map_unavailable)?;
        check_universe_is_playable(&database, &user.role, user.universe_id, "/api/galaxy").await?;
        let universe_id = user
            .universe_id
            .ok_or_else(|| unauthorized("The session names no universe"))?;
        let player_id = user
            .user_id
            .parse::<i32>()
            .map_err(|_| unauthorized("The session names no account"))?;
        let bounds = database.galaxy_bounds().await.map_err(map_fault)?;
        Ok(Self {
            database,
            universe_id,
            player_id,
            bounds,
        })
    }
}

pub(super) fn map_unavailable() -> Response {
    service_unavailable("The galaxy map is unavailable")
}

pub(super) fn map_fault(error: String) -> Response {
    tracing::error!(%error, "galaxy map query failed");
    map_unavailable()
}

pub(super) fn answer(result: Result<Response, Rejection>) -> Response {
    result.unwrap_or_else(axum::response::IntoResponse::into_response)
}

async fn colony_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
) -> Response {
    answer(
        async {
            let map = MapReader::new(database, &user).await?;
            let snapshot = map
                .database
                .galaxy_colonies(map.universe_id, map.player_id)
                .await
                .map_err(map_fault)?;
            Ok(success(snapshot))
        }
        .await,
    )
}

async fn galaxy_overview_handler(
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
) -> Response {
    answer(
        async {
            let map = MapReader::new(database, &user).await?;
            let galaxies = map
                .database
                .galaxy_summary(map.universe_id, map.bounds.max_galaxies)
                .await
                .map_err(map_fault)?;
            Ok(success(
                galaxies
                    .into_iter()
                    .map(|row| GalaxyOverview {
                        galaxy: row.galaxy,
                        systems: map.bounds.max_systems,
                        planets: row.planets,
                        players: row.players,
                        stars: (1..=map.bounds.max_systems)
                            .map(|system| {
                                Star::of(map.universe_id, row.galaxy, system).class.letter()
                            })
                            .collect(),
                    })
                    .collect::<Vec<_>>(),
            ))
        }
        .await,
    )
}

async fn system_view_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path((galaxy, system)): Path<(i32, i32)>,
) -> Response {
    answer(
        async {
            let map = MapReader::new(database, &user).await?;
            validate_system(galaxy, system, &map.bounds)
                .map_err(|error| bad_request(&error.to_string()))?;
            Ok(success(SystemView {
                galaxy,
                system,
                positions: map.bounds.max_positions,
                star: StarView::new(
                    Star::of(map.universe_id, galaxy, system),
                    map.bounds.max_positions,
                ),
                slots: slots(&map, &accounts, galaxy, system).await?,
            }))
        }
        .await,
    )
}

async fn position_view_handler(
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
    AuthUser(user): AuthUser,
    Path((galaxy, system, position)): Path<(i32, i32, i32)>,
) -> Response {
    answer(
        async {
            let map = MapReader::new(database, &user).await?;
            validate_coordinates(Coordinates::new(galaxy, system, position), &map.bounds)
                .map_err(|error| bad_request(&error.to_string()))?;
            let slot = slots(&map, &accounts, galaxy, system)
                .await?
                .into_iter()
                .find(|slot| slot.position == position)
                .unwrap_or_else(|| {
                    slot_view(GalaxySlotRow {
                        position,
                        planet: None,
                        debris_metal: 0,
                        debris_crystal: 0,
                        debris_deuterium: 0,
                    })
                });
            Ok(success(slot))
        }
        .await,
    )
}

async fn slots(
    map: &MapReader,
    accounts: &AccountRepository,
    galaxy: i32,
    system: i32,
) -> Result<Vec<SystemSlot>, Rejection> {
    let rows = map
        .database
        .galaxy_system(map.universe_id, map.player_id, galaxy, system)
        .await
        .map_err(map_fault)?;
    let places = rows
        .iter()
        .filter_map(|row| row.planet.as_ref())
        .flat_map(|planet| {
            let moon = planet.moon.as_ref();
            [
                Some(Subject::planet(
                    &planet.visual_archetype,
                    planet.visual_seed,
                )),
                moon.map(|moon| Subject::moon(moon.visual_seed)),
            ]
        })
        .flatten()
        .collect::<Vec<_>>();
    let mut pictures = Pictures::new(accounts, &Some(map.database.clone()))
        .public(&places)
        .await
        .into_iter();
    // In the same order as above.
    Ok(rows
        .into_iter()
        .map(|row| {
            let mut slot = slot_view(row);
            if slot.planet_name.is_some() {
                slot.pictures = pictures.next();
            }
            if let Some(moon) = &mut slot.moon {
                moon.pictures = pictures.next();
            }
            slot
        })
        .collect())
}

fn slot_view(row: GalaxySlotRow) -> SystemSlot {
    let mut slot = SystemSlot {
        position: row.position,
        status: "empty",
        planet_name: None,
        pictures: None,
        occupant: None,
        player_id: None,
        alliance_tag: None,
        is_own: false,
        is_vacation: false,
        moon: None,
        debris_metal: row.debris_metal,
        debris_crystal: row.debris_crystal,
        debris_deuterium: row.debris_deuterium,
    };
    if let Some(planet) = row.planet {
        slot.status = if planet.on_vacation {
            "vacation"
        } else {
            "active"
        };
        slot.planet_name = Some(planet.name);
        slot.occupant = Some(planet.owner);
        slot.player_id = Some(planet.player_id);
        slot.alliance_tag = planet.alliance_tag;
        slot.is_own = planet.own;
        slot.is_vacation = planet.on_vacation;
        slot.moon = planet.moon.map(|moon| MoonView {
            name: moon.name,
            diameter: moon.diameter,
            pictures: None,
        });
    }
    slot
}
