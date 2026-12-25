//! Joint attacks and the alliance depot (ACS-001 to ACS-012). A group that does
//! not concern the player answers 404, like one that does not exist. A fleet is
//! recalled over `/api/fleet`, and joint defence is launched there as well.

use axum::extract::Path;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use platform_db::{
    AcsGroupView, Database, DepotSupplyInput, DepotView, FleetLaunchInput, FleetWriteError,
};
use serde::Deserialize;

use super::fleet::{
    default_source_kind, default_speed_percent, fleet_error_response, fleet_payload, launch_input,
    preview_payload, repository_unavailable, unix_now, FleetCargoRequest, FleetSendRequest,
    FleetSendShip,
};
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::order_body::OrderBody;
use crate::response::{bad_request, not_found, success};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenRequest {
    /// An attack of the player that is on its way.
    fleet_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InviteRequest {
    username: String,
}

/// An order for a fleet without mission and target, which are those of the group.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JoinRequest {
    /// Needed to join. A preview may leave it out.
    #[serde(default)]
    command_id: String,
    #[serde(default = "default_source_kind")]
    source_kind: String,
    origin_planet_id: String,
    #[serde(default)]
    origin_moon_id: Option<String>,
    ships: Vec<FleetSendShip>,
    #[serde(default)]
    cargo: FleetCargoRequest,
    #[serde(default = "default_speed_percent")]
    speed_percent: i32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SupplyRequest {
    command_id: String,
    fleet_id: String,
    hold_seconds: i64,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/acs", ActorPolicy::Player),
    rule!("GET", "/api/acs/settings", ActorPolicy::Player),
    rule!("POST", "/api/acs", ActorPolicy::Player),
    rule!("GET", "/api/acs/:group_id", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/acs/:group_id/invitations",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/acs/:group_id/decline", ActorPolicy::Player),
    rule!("POST", "/api/acs/:group_id/preview", ActorPolicy::Player),
    rule!("POST", "/api/acs/:group_id/join", ActorPolicy::Player),
    rule!("GET", "/api/depot/:planet_id", ActorPolicy::Player),
    rule!("POST", "/api/depot/:planet_id/supply", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/acs", get(list_groups_handler))
        .route("/api/acs/settings", get(settings_handler))
        .route("/api/acs", post(open_group_handler))
        .route("/api/acs/:group_id", get(get_group_handler))
        .route("/api/acs/:group_id/invitations", post(invite_handler))
        .route("/api/acs/:group_id/decline", post(decline_handler))
        .route("/api/acs/:group_id/preview", post(preview_join_handler))
        .route("/api/acs/:group_id/join", post(join_handler))
        .route("/api/depot/:planet_id", get(depot_handler))
        .route("/api/depot/:planet_id/supply", post(supply_handler))
}

async fn settings_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    let Ok(rules) = database.acs_settings(universe_id).await else {
        return repository_unavailable();
    };
    success(serde_json::json!({
        "acsEnabled": rules.acs_enabled,
        "acsAttackEnabled": rules.acs_enabled && rules.acs_attack_enabled,
        "acsDefendEnabled": rules.acs_enabled && rules.acs_defend_enabled,
        "acsPactsEnabled": rules.acs_enabled && rules.acs_pacts_enabled,
        "acsMaxHoldSeconds": rules.acs_max_hold_seconds,
        "acsMaxHoldingFleets": rules.acs_max_holding_fleets,
        "acsMaxParticipants": rules.acs_max_participants,
        "acsMaxInvitations": rules.acs_max_invitations,
        "acsMaxDelayPercent": rules.acs_max_delay_percent,
        "depotDeuteriumPerHour": rules.depot_deuterium_per_hour,
    }))
}

async fn list_groups_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .acs_groups_for_user(&user.user_id, universe_id)
        .await
    {
        Ok(groups) => success(groups.iter().map(group_payload).collect::<Vec<_>>()),
        Err(error) => refused(error),
    }
}

async fn open_group_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    OrderBody(input): OrderBody<OpenRequest>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .open_acs_group(&user.user_id, universe_id, &input.fleet_id)
        .await
    {
        Ok(group_id) => {
            show_group(&database, &user.user_id, universe_id, &group_id.to_string()).await
        }
        Err(FleetWriteError::NotFound) => not_found("Fleet not found"),
        Err(error) => refused(error),
    }
}

async fn get_group_handler(
    AuthUser(user): AuthUser,
    Path(group_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    show_group(&database, &user.user_id, universe_id, &group_id).await
}

async fn invite_handler(
    AuthUser(user): AuthUser,
    Path(group_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
    OrderBody(input): OrderBody<InviteRequest>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .invite_to_acs_group(&user.user_id, universe_id, &group_id, &input.username)
        .await
    {
        Ok(()) => show_group(&database, &user.user_id, universe_id, &group_id).await,
        Err(error) => refused(error),
    }
}

async fn decline_handler(
    AuthUser(user): AuthUser,
    Path(group_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .decline_acs_invitation(&user.user_id, universe_id, &group_id)
        .await
    {
        Ok(()) => success(serde_json::json!({"declined": true})),
        Err(error) => refused(error),
    }
}

async fn preview_join_handler(
    AuthUser(user): AuthUser,
    Path(group_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
    OrderBody(input): OrderBody<JoinRequest>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    let launch = match join_input(&database, user.user_id, universe_id, &group_id, input).await {
        Ok(launch) => launch,
        Err(response) => return *response,
    };
    match database.preview_fleet(launch).await {
        Ok(preview) => success(preview_payload(&preview)),
        Err(error) => fleet_error_response(error),
    }
}

async fn join_handler(
    AuthUser(user): AuthUser,
    Path(group_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
    OrderBody(input): OrderBody<JoinRequest>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    let launch = match join_input(&database, user.user_id, universe_id, &group_id, input).await {
        Ok(launch) => launch,
        Err(response) => return *response,
    };
    match database.launch_fleet(launch).await {
        Ok(result) => success(serde_json::json!({
            "accepted": true,
            "idempotentReplay": result.idempotent_replay,
            "fleet": fleet_payload(result.mission, unix_now(), true)
        })),
        Err(error) => fleet_error_response(error),
    }
}

async fn depot_handler(
    AuthUser(user): AuthUser,
    Path(planet_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .alliance_depot(&user.user_id, universe_id, &planet_id)
        .await
    {
        Ok(Some(depot)) => success(depot_payload(&depot)),
        Ok(None) => not_found("Planet not found"),
        Err(error) => refused(error),
    }
}

async fn supply_handler(
    AuthUser(user): AuthUser,
    Path(planet_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
    OrderBody(input): OrderBody<SupplyRequest>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .supply_holding_fleet(&DepotSupplyInput {
            user_id: user.user_id,
            universe_id,
            command_id: input.command_id,
            planet_id,
            fleet_id: input.fleet_id,
            hold_seconds: input.hold_seconds,
        })
        .await
    {
        Ok(supply) => success(serde_json::json!({
            "deuterium": supply.deuterium,
            "holdSeconds": supply.hold_seconds,
            "holdsUntil": supply.holds_until_unix,
            "idempotentReplay": supply.idempotent_replay
        })),
        Err(FleetWriteError::NotFound) => not_found("Planet or fleet not found"),
        Err(error) => refused(error),
    }
}

async fn show_group(
    database: &Database,
    user_id: &str,
    universe_id: i64,
    group_id: &str,
) -> Response {
    match database
        .acs_group_for_user(user_id, universe_id, group_id)
        .await
    {
        Ok(Some(group)) => success(group_payload(&group)),
        Ok(None) => refused(FleetWriteError::NotFound),
        Err(error) => refused(error),
    }
}

/// The launch order of a joining fleet, aimed at the target of the group.
async fn join_input(
    database: &Database,
    user_id: String,
    universe_id: i64,
    group_id: &str,
    input: JoinRequest,
) -> Result<FleetLaunchInput, Box<Response>> {
    let group = match database
        .acs_group_for_user(&user_id, universe_id, group_id)
        .await
    {
        Ok(Some(group)) => group,
        Ok(None) => return Err(Box::new(refused(FleetWriteError::NotFound))),
        Err(error) => return Err(Box::new(refused(error))),
    };
    let mut launch = launch_input(
        user_id,
        universe_id,
        FleetSendRequest {
            command_id: input.command_id,
            mission: "acs_join".to_string(),
            source_kind: input.source_kind,
            origin_planet_id: input.origin_planet_id,
            origin_moon_id: input.origin_moon_id,
            target_kind: group.target_kind,
            target_galaxy: group.galaxy,
            target_system: group.system,
            target_position: group.position,
            ships: input.ships,
            cargo: input.cargo,
            speed_percent: input.speed_percent,
            hold_seconds: 0,
        },
    )
    .map_err(|rejection| Box::new(rejection.into_response()))?;
    launch.acs_group_id = Some(group.id);
    Ok(launch)
}

fn group_payload(group: &AcsGroupView) -> serde_json::Value {
    let members = group
        .members
        .iter()
        .map(|member| {
            serde_json::json!({
                "playerId": member.user_id,
                "username": member.username,
                "leads": member.leads,
                "takingPart": member.taking_part,
                "ownFleetId": member.own_fleet_id
            })
        })
        .collect::<Vec<_>>();
    let mut payload = serde_json::json!({
        "groupId": group.id,
        "status": group.status,
        "role": group.role,
        "target": {
            "kind": group.target_kind,
            "galaxy": group.galaxy,
            "system": group.system,
            "position": group.position
        },
        "now": group.now_unix,
        "arrivesAt": group.arrives_at_unix,
        "latestArrivalAt": group.latest_arrival_unix,
        "maxParticipants": group.max_participants,
        "members": members
    });
    if group.role == "leader" {
        payload["invitations"] = group
            .invitations
            .iter()
            .map(|invitation| {
                serde_json::json!({
                    "playerId": invitation.user_id,
                    "username": invitation.username,
                    "status": invitation.status
                })
            })
            .collect();
    }
    payload
}

fn depot_payload(depot: &DepotView) -> serde_json::Value {
    let guests = depot
        .guests
        .iter()
        .map(|guest| {
            serde_json::json!({
                "fleetId": guest.fleet_id,
                "username": guest.username,
                "atMoon": guest.at_moon,
                "holdsUntil": guest.holds_until_unix,
                "longestExtensionSeconds": guest.longest_extension_seconds,
                "deuteriumPerHour": guest.deuterium_per_hour
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "planetId": depot.planet_id,
        "level": depot.level,
        "available": depot.available,
        "fleets": guests
    })
}

fn refused(error: FleetWriteError) -> Response {
    match error {
        FleetWriteError::NotFound => not_found("Joint attack not found"),
        other => fleet_error_response(other),
    }
}

fn universe_required() -> Response {
    bad_request("Fleet actions require a universe-scoped session")
}
