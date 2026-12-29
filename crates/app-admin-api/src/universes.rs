//! Creating, opening, closing and changing universes (ACT-015). A merge, which
//! is planned first, is at the API gateway: `PATCH /api/universe/:id/merge`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, patch};
use axum::{Extension, Json, Router};
use game_universe::{LocalizedText, UniverseState};
use platform_auth::Permission;
use platform_db::{StaffChange, StaffError, UniverseChange};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{missing_step, AdminPolicy, RoutePolicy, Staff};
use crate::commands::change;
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

/// Closing one also asks for a sign-in proof; the change itself checks that.
const MANAGE: AdminPolicy = AdminPolicy::requires(Permission::UniverseManage);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/universes/:id/registrations", MANAGE),
    RoutePolicy::new("POST", "/api/admin/universes/:id/registrations", MANAGE),
    RoutePolicy::new("GET", "/api/admin/places", AdminPolicy::Staff),
    RoutePolicy::new("GET", "/api/admin/universes", MANAGE),
    RoutePolicy::new("POST", "/api/admin/universes", MANAGE),
    RoutePolicy::new("PATCH", "/api/admin/universes/:id", MANAGE),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/admin/universes/:id/registrations",
            get(registrations).post(review),
        )
        .route("/api/admin/places", get(places))
        .route("/api/admin/universes", get(list).post(create))
        .route("/api/admin/universes/:id", patch(update))
}

/// The databases and what is in them, so that a page can ask which one is meant.
/// Names of universes are public, and how many play in them as well.
async fn places(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    if let Some(step) = missing_step(&staff.access) {
        return error(StatusCode::FORBIDDEN, step);
    }
    let draining = match state.router.shard_is_draining(&state.shard_id).await {
        Ok(draining) => draining,
        Err(cause) => return staff_error(StaffError::Database(cause.to_string())),
    };
    match state.database.list_universes().await {
        Ok(universes) => ok(json!({
            "shards": [{
                "shardId": state.shard_id,
                "takesUniverses": !draining,
                "players": universes.iter().map(|universe| universe.player_count).sum::<i64>(),
            }],
            "universes": universes.iter().map(|universe| json!({
                "id": universe.id,
                "name": universe.name,
                "state": universe.state.as_str(),
                "mergedInto": universe.merged_into,
                "shardId": state.shard_id,
            })).collect::<Vec<_>>(),
        })),
        Err(cause) => staff_error(StaffError::Database(cause)),
    }
}

/// `servers` is this shard alone. Joined with the others, and named like every
/// row, it says where a new universe can go.
async fn list(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    let takes_new = crate::shards::takes_universes(&state).await.is_ok();
    let universes = match state.database.list_universes().await {
        Ok(rows) => rows,
        Err(cause) => return staff_error(StaffError::Database(cause)),
    };
    let mut rows = Vec::new();
    for universe in universes.iter().filter(|universe| {
        staff
            .access
            .allows_in(Permission::UniverseManage, universe.id)
    }) {
        let notices = match state.database.staff_universe_notices(universe.id).await {
            Ok(rows) => rows,
            Err(cause) => return staff_error(cause),
        };
        let invitations = match state.database.universe_invitations(universe.id).await {
            Ok(rows) => rows,
            Err(cause) => return staff_error(StaffError::Database(cause)),
        };
        rows.push(json!({
            "notices": notices,
            "season": universe.season,
            "paidBoosts": universe.paid_boosts,
            "launchAt": universe.launch_at,
            "playHours": universe.play_hours,
            "nextOpenAt": universe.next_open_at,
            "preregistrationOpen": universe.preregistration_open,
            "invitationOnly": universe.invitation_only,
            "showSelectorWhenSingle": universe.show_selector_when_single,
            "invitations": invitations.iter().map(|inv| json!({
                "id": inv.id, "expiresAt": inv.expires_at, "maxUses": inv.max_uses,
                "uses": inv.uses, "revoked": inv.revoked,
            })).collect::<Vec<_>>(),
            "id": universe.id,
            "name": universe.name,
            "description": universe.description,
            "state": universe.state.as_str(),
            "speed": universe.speed,
            "fleetSpeedMultiplierMilli": universe.fleet_speed_multiplier_milli,
            "registrationOpen": universe.registration_open,
            "seed": universe.seed,
            "players": universe.player_count,
            "announcement": universe.announcement,
            "maintenanceNotice": universe.maintenance_notice,
            "mergedInto": universe.merged_into,
        }));
    }
    ok(json!({"servers": [{"takesNew": takes_new}], "universes":rows}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateBody {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    play_hours: Value,
    speed: i64,
    registration_open: bool,
    seed: Option<i64>,
}

async fn create(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    if let Err(refused) = crate::shards::takes_universes(&state).await {
        return staff_error(refused);
    }
    let created = change(&state.database, &staff.actor, body, |body: CreateBody| {
        Ok(StaffChange::CreateUniverse {
            name: body.name,
            description: body.description,
            play_hours: body.play_hours,
            speed: body.speed,
            registration_open: body.registration_open,
            seed: body.seed,
        })
    })
    .await;
    match created {
        Ok(answer) => {
            if let Some(id) = answer["createdUniverseId"].as_i64() {
                // It exists now. If this fails, the sharding worker enters it.
                if let Err(cause) = state.router.enter_new_universe(id, &state.shard_id).await {
                    tracing::warn!(%cause, universe_id = id, "a new universe is not in the directory yet");
                }
            }
            ok(answer)
        }
        Err(refused) => staff_error(refused),
    }
}

/// One change at a time, so that the audit log says which.
#[derive(Deserialize)]
#[serde(
    tag = "change",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum UpdateBody {
    Season {
        ladder_id: i32,
        price: i32,
    },
    Rename {
        name: String,
    },
    #[serde(rename = "play_hours", alias = "playHours")]
    PlayHours {
        play_hours: Value,
    },
    Description {
        description: String,
    },
    Seed {
        seed: i64,
    },
    Speed {
        speed: Option<i64>,
        fleet_speed_multiplier_milli: Option<i64>,
    },
    Registration {
        open: bool,
    },
    Access {
        launch_at: Option<i64>,
        preregistration_open: bool,
        invitation_only: bool,
        show_selector_when_single: bool,
    },
    IssueInvitation {
        expires_at: i64,
        max_uses: i32,
    },
    RevokeInvitation {
        id: i64,
    },
    Publish {
        text: LocalizedText,
        player_ids: Vec<i32>,
        mode: String,
    },
    Withdraw {
        notice_id: i64,
    },
    Announcement {
        text: LocalizedText,
    },
    State {
        state: String,
        #[serde(default)]
        text: LocalizedText,
    },
}

async fn update(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(universe_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    let mut issued = None;
    let result = change(&state.database, &staff.actor, body, |body: UpdateBody| {
        Ok(StaffChange::ChangeUniverse {
            universe_id,
            change: match body {
                UpdateBody::Season { ladder_id, price } => {
                    UniverseChange::Season { ladder_id, price }
                }
                UpdateBody::Rename { name } => UniverseChange::Rename(name),
                UpdateBody::PlayHours { play_hours } => UniverseChange::PlayHours(play_hours),
                UpdateBody::Description { description } => UniverseChange::Description(description),
                UpdateBody::Seed { seed } => UniverseChange::Seed(seed),
                UpdateBody::Speed {
                    speed: None,
                    fleet_speed_multiplier_milli: None,
                } => return Err(StaffError::Invalid("speed")),
                UpdateBody::Speed {
                    speed,
                    fleet_speed_multiplier_milli,
                } => UniverseChange::Speed {
                    speed,
                    fleet_speed_multiplier_milli,
                },
                UpdateBody::Registration { open } => UniverseChange::Registration(open),
                UpdateBody::Access {
                    launch_at,
                    preregistration_open,
                    invitation_only,
                    show_selector_when_single,
                } => UniverseChange::Access {
                    launch_at,
                    preregistration_open,
                    invitation_only,
                    show_selector_when_single,
                },
                UpdateBody::IssueInvitation {
                    expires_at,
                    max_uses,
                } => {
                    // Only the digest enters the command fingerprint. A retry with
                    // the same command ID cannot issue or reveal a second secret.
                    let token = platform_auth::generate_opaque_refresh_token();
                    let token_hash = platform_auth::refresh_token_digest(&token).to_vec();
                    issued = Some(token);
                    UniverseChange::IssueInvitation {
                        expires_at,
                        max_uses,
                        token_hash,
                    }
                }
                UpdateBody::RevokeInvitation { id } => UniverseChange::RevokeInvitation { id },
                UpdateBody::Publish {
                    text,
                    player_ids,
                    mode,
                } => {
                    return Ok(StaffChange::PublishNotice {
                        universe_id,
                        text,
                        player_ids,
                        mode,
                    });
                }
                UpdateBody::Withdraw { notice_id } => {
                    return Ok(StaffChange::WithdrawNotice {
                        universe_id,
                        notice_id,
                    });
                }
                UpdateBody::Announcement { text } => UniverseChange::Announcement(text),
                UpdateBody::State { state, text } => UniverseChange::State {
                    next: UniverseState::parse(&state).ok_or(StaffError::Invalid("state"))?,
                    notice: text,
                },
            },
        })
    })
    .await;
    match result {
        Ok(mut answer) => {
            // A rehearsal only describes the action. It never issues a link.
            if let Some(token) = issued.filter(|_| answer["issuedInvitationId"].is_i64()) {
                answer["token"] = json!(token);
            }
            ok(answer)
        }
        Err(refused) => staff_error(refused),
    }
}

async fn registrations(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
) -> Response {
    if !staff.access.allows_in(Permission::UniverseManage, id) {
        return error(StatusCode::FORBIDDEN, "forbidden");
    }
    match state.database.registration_queue(id).await {
        Ok(queue) => ok(queue),
        Err(e) => staff_error(StaffError::Database(e)),
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum ReviewBody {
    Settings {
        announcement: String,
        approval_required: bool,
        registration_open: bool,
        preregistration_open: bool,
    },
    Approve {
        user_id: i32,
    },
    Reject {
        user_id: i32,
    },
}
async fn review(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(universe_id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    crate::commands::run(&state.database, &staff.actor, body, |body: ReviewBody| {
        Ok(StaffChange::ChangeUniverse {
            universe_id,
            change: match body {
                ReviewBody::Settings {
                    announcement,
                    approval_required,
                    registration_open,
                    preregistration_open,
                } => UniverseChange::SignupPolicy {
                    announcement: announcement.trim().into(),
                    approval_required,
                    registration_open,
                    preregistration_open,
                },
                ReviewBody::Approve { user_id } => UniverseChange::RegistrationReview {
                    user_id,
                    approve: true,
                },
                ReviewBody::Reject { user_id } => UniverseChange::RegistrationReview {
                    user_id,
                    approve: false,
                },
            },
        })
    })
    .await
}
