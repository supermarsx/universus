//! Alliances: directory, membership, ranks, diplomacy, circulars and treasury.
//!
//! `/api/alliances` is about any alliance of the caller's universe,
//! `/api/alliance` about the caller's own. Names, descriptions, applications and
//! declarations are text of players: they are sent as written, and the page
//! escapes them.

use std::collections::BTreeSet;

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, JsonRejection};
use axum::extract::{Path, Query};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use game_alliance::{AllianceRank, AllianceRight, LOGO_PRESETS};
use platform_db::{
    AllianceApplicationRow, AllianceCircularInput, AllianceError, AllianceFoundInput,
    AllianceInvitationRow, AllianceMemberRow, AlliancePageChange, AllianceProfileRow, CargoShips,
    Database, TreasuryDeliveryRow, TreasuryEntryRow, TreasuryMove, TreasuryMoveInput,
    ALLIANCE_PAGE_SIZE,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth_guard::AuthUser;
use crate::authorization::{numeric_subject, rule, ActorPolicy, RouteAuthorization};
use crate::response::{
    bad_request, conflict, not_found, refused, service_unavailable, success, Rejection,
};

const UNAVAILABLE: &str = "Alliances are unavailable";

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/alliances", ActorPolicy::Player),
    rule!("POST", "/api/alliances", ActorPolicy::Player),
    rule!("GET", "/api/alliances/:alliance_id", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/alliances/:alliance_id/members",
        ActorPolicy::Player
    ),
    // An <img> sends no token, and the picture is meant for everyone.
    rule!(
        "GET",
        "/api/alliances/:alliance_id/logo",
        ActorPolicy::Public
    ),
    rule!(
        "POST",
        "/api/alliances/:alliance_id/applications",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/alliance", ActorPolicy::Player),
    rule!("PUT", "/api/alliance", ActorPolicy::Player),
    rule!("PUT", "/api/alliance/logo", ActorPolicy::Player),
    rule!("POST", "/api/alliance/leave", ActorPolicy::Player),
    rule!("POST", "/api/alliance/transfer", ActorPolicy::Player),
    rule!("POST", "/api/alliance/disband", ActorPolicy::Player),
    rule!("GET", "/api/alliance/members", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/alliance/members/:user_id/kick",
        ActorPolicy::Player
    ),
    rule!(
        "PUT",
        "/api/alliance/members/:user_id/rank",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/alliance/ranks", ActorPolicy::Player),
    rule!("PUT", "/api/alliance/ranks/:rank", ActorPolicy::Player),
    rule!("GET", "/api/alliance/applications", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/alliance/applications/:application_id/accept",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/alliance/applications/:application_id/refuse",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/alliance/my-applications", ActorPolicy::Player),
    rule!(
        "DELETE",
        "/api/alliance/my-applications/:application_id",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/alliance/invitations", ActorPolicy::Player),
    rule!("POST", "/api/alliance/invitations", ActorPolicy::Player),
    rule!(
        "DELETE",
        "/api/alliance/invitations/:invitation_id",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/alliance/my-invitations", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/alliance/my-invitations/:invitation_id/accept",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/alliance/my-invitations/:invitation_id/decline",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/alliance/circulars", ActorPolicy::Player),
    rule!("GET", "/api/alliance/operations", ActorPolicy::Player),
    rule!("POST", "/api/alliance/operations", ActorPolicy::Player),
    rule!("GET", "/api/alliance/diplomacy", ActorPolicy::Player),
    rule!("POST", "/api/alliance/diplomacy/pacts", ActorPolicy::Player),
    rule!(
        "DELETE",
        "/api/alliance/diplomacy/pacts/:alliance_id",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/alliance/diplomacy/wars", ActorPolicy::Player),
    rule!("POST", "/api/alliance/diplomacy/peace", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/alliance/diplomacy/proposals/:proposal_id/accept",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/alliance/diplomacy/proposals/:proposal_id/refuse",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/alliance/treasury", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/alliance/treasury/deposit",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/alliance/treasury/withdraw",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/alliances", get(directory_handler))
        .route("/api/alliances", post(found_handler))
        .route("/api/alliances/:alliance_id", get(profile_handler))
        .route("/api/alliances/:alliance_id/members", get(roster_handler))
        .route("/api/alliances/:alliance_id/logo", get(logo_handler))
        .route(
            "/api/alliances/:alliance_id/applications",
            post(apply_handler),
        )
        .route("/api/alliance", get(home_handler))
        .route("/api/alliance", put(change_page_handler))
        .route("/api/alliance/logo", put(upload_logo_handler))
        .route("/api/alliance/leave", post(leave_handler))
        .route("/api/alliance/transfer", post(transfer_handler))
        .route("/api/alliance/disband", post(disband_handler))
        .route("/api/alliance/members", get(own_roster_handler))
        .route("/api/alliance/members/:user_id/kick", post(kick_handler))
        .route(
            "/api/alliance/members/:user_id/rank",
            put(change_rank_handler),
        )
        .route("/api/alliance/ranks", get(ranks_handler))
        .route("/api/alliance/ranks/:rank", put(set_rights_handler))
        .route("/api/alliance/applications", get(applications_handler))
        .route(
            "/api/alliance/applications/:application_id/accept",
            post(accept_application_handler),
        )
        .route(
            "/api/alliance/applications/:application_id/refuse",
            post(refuse_application_handler),
        )
        .route(
            "/api/alliance/my-applications",
            get(own_applications_handler),
        )
        .route(
            "/api/alliance/my-applications/:application_id",
            delete(withdraw_application_handler),
        )
        .route("/api/alliance/invitations", get(sent_invitations_handler))
        .route("/api/alliance/invitations", post(invite_handler))
        .route(
            "/api/alliance/invitations/:invitation_id",
            delete(withdraw_invitation_handler),
        )
        .route(
            "/api/alliance/my-invitations",
            get(received_invitations_handler),
        )
        .route(
            "/api/alliance/my-invitations/:invitation_id/accept",
            post(accept_invitation_handler),
        )
        .route(
            "/api/alliance/my-invitations/:invitation_id/decline",
            post(decline_invitation_handler),
        )
        .route("/api/alliance/circulars", post(circular_handler))
        .route(
            "/api/alliance/operations",
            get(operations).post(change_operations),
        )
        .route("/api/alliance/diplomacy", get(diplomacy_handler))
        .route("/api/alliance/diplomacy/pacts", post(propose_pact_handler))
        .route(
            "/api/alliance/diplomacy/pacts/:alliance_id",
            delete(end_pact_handler),
        )
        .route("/api/alliance/diplomacy/wars", post(declare_war_handler))
        .route("/api/alliance/diplomacy/peace", post(propose_peace_handler))
        .route(
            "/api/alliance/diplomacy/proposals/:proposal_id/accept",
            post(accept_proposal_handler),
        )
        .route(
            "/api/alliance/diplomacy/proposals/:proposal_id/refuse",
            post(refuse_proposal_handler),
        )
        .route("/api/alliance/treasury", get(treasury_handler))
        .route("/api/alliance/treasury/deposit", post(deposit_handler))
        .route("/api/alliance/treasury/withdraw", post(withdraw_handler))
}

type Handled = Result<Response, Rejection>;
type Db = Extension<Option<Database>>;
type Body<T> = Result<Json<T>, JsonRejection>;

/// The signed-in player and the database.
fn caller(
    user: &platform_auth::AuthUser,
    database: Option<Database>,
) -> Result<(i32, Database), Rejection> {
    let database = database.ok_or_else(|| Rejection::from(service_unavailable(UNAVAILABLE)))?;
    let user_id = i32::try_from(numeric_subject(&user.user_id))
        .map_err(|_| Rejection::from(bad_request("Invalid user id")))?;
    Ok((user_id, database))
}

fn forbidden(message: &str) -> Response {
    refused(StatusCode::FORBIDDEN, message)
}

fn refuse(error: AllianceError) -> Rejection {
    let message = error.to_string();
    match error {
        AllianceError::NotFound(_) | AllianceError::NotMember => not_found(&message),
        AllianceError::Forbidden(_) => forbidden(&message),
        AllianceError::Invalid(_) => bad_request(&message),
        AllianceError::UniverseMerging(merge) => super::universe::merging_refusal(&merge, &message),
        AllianceError::UniverseNotOnline(access) => super::universe::not_playable(*access),
        AllianceError::Conflict(_)
        | AllianceError::InsufficientResources
        | AllianceError::LimitReached { .. } => conflict(&message),
        AllianceError::Retryable(_) => {
            tracing::warn!(%message, "alliance action rolled back");
            service_unavailable("Someone else changed this at the same moment. Try again")
        }
        AllianceError::Database(_) => {
            tracing::error!(%message, "alliance database error");
            service_unavailable(UNAVAILABLE)
        }
    }
    .into()
}

fn body<T>(payload: Body<T>) -> Result<T, Rejection> {
    payload
        .map(|Json(value)| value)
        .map_err(|_| bad_request("Invalid request body").into())
}

fn id(value: &str) -> Result<i32, Rejection> {
    value
        .parse::<i32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| bad_request("Invalid number").into())
}

fn done() -> Response {
    success(json!({ "done": true }))
}

// ---------------------------------------------------------------------------
// Payloads
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct DirectoryQuery {
    search: Option<String>,
    page: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoundRequest {
    name: String,
    tag: String,
    #[serde(default)]
    description: String,
    planet_id: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PageRequest {
    description: Option<String>,
    logo_preset: Option<String>,
    applications_open: Option<bool>,
}

#[derive(Deserialize)]
struct ApplyRequest {
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemberRequest {
    user_id: i32,
}

#[derive(Deserialize)]
struct DisbandRequest {
    tag: String,
}

#[derive(Deserialize)]
struct RankRequest {
    rank: String,
}

#[derive(Deserialize)]
struct RightsRequest {
    rights: Vec<String>,
}

#[derive(Deserialize)]
struct InviteRequest {
    username: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CircularRequest {
    command_id: String,
    subject: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OtherAllianceRequest {
    alliance_id: i32,
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct TreasuryQuery {
    before: Option<i64>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TransferRequest {
    command_id: String,
    planet_id: i32,
    #[serde(default)]
    metal: i64,
    #[serde(default)]
    crystal: i64,
    #[serde(default)]
    deuterium: i64,
    ships: TransferShips,
}

/// The cargo ships that fly to the treasury. Others are refused, not ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TransferShips {
    #[serde(default)]
    small_cargo: i64,
    #[serde(default)]
    large_cargo: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProfilePayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    public_relations: Option<Value>,
    id: i32,
    name: String,
    tag: String,
    description: String,
    logo_preset: String,
    /// Set when a picture was uploaded. It replaces the preset.
    logo_url: Option<String>,
    applications_open: bool,
    founder_id: i32,
    founder_name: String,
    member_count: i64,
    score: i64,
    rank: i64,
    created_at: i64,
}

impl From<AllianceProfileRow> for ProfilePayload {
    fn from(row: AllianceProfileRow) -> Self {
        Self {
            public_relations: None,
            logo_url: row.has_uploaded_logo.then(|| {
                format!(
                    "/api/alliances/{}/logo?universe={}",
                    row.id, row.universe_id
                )
            }),
            id: row.id,
            name: row.name,
            tag: row.tag,
            description: row.description,
            logo_preset: row.logo_preset,
            applications_open: row.applications_open,
            founder_id: row.founder_id,
            founder_name: row.founder_name,
            member_count: row.member_count,
            score: row.score,
            rank: row.rank,
            created_at: row.created_at_unix,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HomePayload {
    #[serde(flatten)]
    profile: ProfilePayload,
    my_rank: AllianceRank,
    my_rights: BTreeSet<AllianceRight>,
    logo_presets: &'static [&'static str],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MemberPayload {
    user_id: i32,
    username: String,
    role: AllianceRank,
    points: i64,
    joined_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    online: Option<bool>,
}

fn members(rows: Vec<AllianceMemberRow>) -> Response {
    success(
        rows.into_iter()
            .map(|row| MemberPayload {
                user_id: row.user_id,
                username: row.username,
                role: row.rank,
                points: row.score,
                joined_at: row.joined_at_unix,
                online: row.online,
            })
            .collect::<Vec<_>>(),
    )
}

fn applications(rows: Vec<AllianceApplicationRow>) -> Response {
    success(
        rows.into_iter()
            .map(|row| {
                json!({
                    "id": row.id,
                    "allianceId": row.alliance_id,
                    "allianceTag": row.alliance_tag,
                    "allianceName": row.alliance_name,
                    "userId": row.user_id,
                    "username": row.username,
                    "points": row.score,
                    "message": row.message,
                    "createdAt": row.created_at_unix
                })
            })
            .collect::<Vec<_>>(),
    )
}

fn invitations(rows: Vec<AllianceInvitationRow>) -> Response {
    success(
        rows.into_iter()
            .map(|row| {
                json!({
                    "id": row.id,
                    "allianceId": row.alliance_id,
                    "allianceTag": row.alliance_tag,
                    "allianceName": row.alliance_name,
                    "userId": row.user_id,
                    "username": row.username,
                    "createdAt": row.created_at_unix,
                    "expiresAt": row.expires_at_unix
                })
            })
            .collect::<Vec<_>>(),
    )
}

fn treasury_delivery(row: TreasuryDeliveryRow) -> Value {
    json!({
        "id": row.id,
        "direction": row.direction,
        "status": row.status,
        "userId": row.user_id,
        "username": row.username,
        "metal": row.metal,
        "crystal": row.crystal,
        "deuterium": row.deuterium,
        "arrivesAt": row.arrives_at_unix
    })
}

fn treasury_entry(row: TreasuryEntryRow) -> Value {
    json!({
        "id": row.id,
        "kind": row.kind,
        "userId": row.user_id,
        "username": row.username,
        "metal": row.metal,
        "crystal": row.crystal,
        "deuterium": row.deuterium,
        "after": {
            "metal": row.metal_after,
            "crystal": row.crystal_after,
            "deuterium": row.deuterium_after
        },
        "createdAt": row.created_at_unix
    })
}

// ---------------------------------------------------------------------------
// Any alliance
// ---------------------------------------------------------------------------

async fn directory_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Query(query): Query<DirectoryQuery>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let page = query.page.unwrap_or(1).max(1);
    let (rows, total) = database
        .alliance_directory(user_id, query.search.as_deref().unwrap_or(""), page)
        .await
        .map_err(refuse)?;
    let alliances = rows
        .into_iter()
        .map(ProfilePayload::from)
        .collect::<Vec<_>>();
    Ok(success(json!({
        "alliances": alliances,
        "page": page,
        "pageSize": ALLIANCE_PAGE_SIZE,
        "total": total
    })))
}

async fn found_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<FoundRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let alliance_id = database
        .found_alliance(
            user_id,
            &AllianceFoundInput {
                name: input.name,
                tag: input.tag,
                description: input.description,
                planet_id: input.planet_id,
            },
        )
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "id": alliance_id })))
}

async fn profile_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(alliance_id): Path<String>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let row = database
        .alliance_profile(user_id, id(&alliance_id)?)
        .await
        .map_err(refuse)?;
    let relations = database
        .public_alliance_relations(row.id, row.universe_id)
        .await
        .map_err(refuse)?;
    let mut payload = ProfilePayload::from(row);
    payload.public_relations = relations;
    Ok(success(payload))
}

async fn roster_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(alliance_id): Path<String>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .alliance_roster(user_id, id(&alliance_id)?)
        .await
        .map(members)
        .map_err(refuse)
}

async fn logo_handler(Extension(db): Db, Path(alliance_id): Path<String>) -> Handled {
    let database = db.ok_or_else(|| Rejection::from(service_unavailable(UNAVAILABLE)))?;
    let (content_type, image) = database
        .alliance_logo(id(&alliance_id)?)
        .await
        .map_err(refuse)?;
    let content_type = HeaderValue::from_str(&content_type)
        .map_err(|_| Rejection::from(service_unavailable(UNAVAILABLE)))?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'; sandbox"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=300"),
            ),
        ],
        image,
    )
        .into_response())
}

async fn apply_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(alliance_id): Path<String>,
    payload: Body<ApplyRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let application_id = database
        .apply_to_alliance(user_id, id(&alliance_id)?, &input.message)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "id": application_id })))
}

// ---------------------------------------------------------------------------
// The caller's alliance
// ---------------------------------------------------------------------------

async fn home_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let home = database.alliance_home(user_id).await.map_err(refuse)?;
    let relations = database
        .public_alliance_relations(home.profile.id, home.profile.universe_id)
        .await
        .map_err(refuse)?;
    let mut profile = ProfilePayload::from(home.profile);
    profile.public_relations = relations;
    Ok(success(HomePayload {
        profile,
        my_rank: home.my_rank,
        my_rights: home.my_rights,
        logo_presets: &LOGO_PRESETS,
    }))
}

async fn change_page_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<PageRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    database
        .change_alliance_page(
            user_id,
            &AlliancePageChange {
                description: input.description,
                logo_preset: input.logo_preset,
                applications_open: input.applications_open,
            },
        )
        .await
        .map_err(refuse)?;
    Ok(done())
}

/// The body is the picture itself.
async fn upload_logo_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Result<Bytes, BytesRejection>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let bytes = payload.map_err(|_| Rejection::from(bad_request("The logo is too large")))?;
    database
        .upload_alliance_logo(user_id, &bytes)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn leave_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database.leave_alliance(user_id).await.map_err(refuse)?;
    Ok(done())
}

async fn transfer_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<MemberRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    database
        .transfer_alliance(user_id, input.user_id)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn disband_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<DisbandRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    database
        .disband_alliance(user_id, &input.tag)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn own_roster_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let home = database.alliance_home(user_id).await.map_err(refuse)?;
    database
        .alliance_roster(user_id, home.profile.id)
        .await
        .map(members)
        .map_err(refuse)
}

async fn kick_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(member_id): Path<String>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .kick_alliance_member(user_id, id(&member_id)?)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn change_rank_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(member_id): Path<String>,
    payload: Body<RankRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    database
        .change_alliance_rank(user_id, id(&member_id)?, rank(&input.rank)?)
        .await
        .map_err(refuse)?;
    Ok(done())
}

fn rank(value: &str) -> Result<AllianceRank, Rejection> {
    AllianceRank::parse(value).ok_or_else(|| bad_request("Unknown rank").into())
}

async fn ranks_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let ranks = database
        .alliance_rank_rights(user_id)
        .await
        .map_err(refuse)?
        .into_iter()
        .map(|(rank, rights)| {
            json!({ "rank": rank, "rights": rights, "fixed": rank.has_every_right() })
        })
        .collect::<Vec<_>>();
    Ok(success(ranks))
}

async fn set_rights_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(name): Path<String>,
    payload: Body<RightsRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let rights = body(payload)?
        .rights
        .iter()
        .map(|right| AllianceRight::parse(right).ok_or_else(|| bad_request("Unknown right").into()))
        .collect::<Result<BTreeSet<_>, Rejection>>()?;
    database
        .set_alliance_rank_rights(user_id, rank(&name)?, &rights)
        .await
        .map_err(refuse)?;
    Ok(done())
}

// ---------------------------------------------------------------------------
// Applications and invitations
// ---------------------------------------------------------------------------

async fn applications_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .alliance_applications(user_id)
        .await
        .map(applications)
        .map_err(refuse)
}

async fn accept_application_handler(
    user: AuthUser,
    db: Db,
    Path(application_id): Path<String>,
) -> Handled {
    answer_application(user, db, &application_id, true).await
}

async fn refuse_application_handler(
    user: AuthUser,
    db: Db,
    Path(application_id): Path<String>,
) -> Handled {
    answer_application(user, db, &application_id, false).await
}

async fn answer_application(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    application_id: &str,
    accept: bool,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .answer_alliance_application(user_id, id(application_id)?, accept)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn own_applications_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .own_alliance_applications(user_id)
        .await
        .map(applications)
        .map_err(refuse)
}

async fn withdraw_application_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(application_id): Path<String>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .withdraw_alliance_application(user_id, id(&application_id)?)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn sent_invitations_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .sent_alliance_invitations(user_id)
        .await
        .map(invitations)
        .map_err(refuse)
}

async fn invite_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<InviteRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let invitation_id = database
        .invite_to_alliance(user_id, &input.username)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "id": invitation_id })))
}

async fn withdraw_invitation_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(invitation_id): Path<String>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .withdraw_alliance_invitation(user_id, id(&invitation_id)?)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn received_invitations_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .received_alliance_invitations(user_id)
        .await
        .map(invitations)
        .map_err(refuse)
}

async fn accept_invitation_handler(
    user: AuthUser,
    db: Db,
    Path(invitation_id): Path<String>,
) -> Handled {
    answer_invitation(user, db, &invitation_id, true).await
}

async fn decline_invitation_handler(
    user: AuthUser,
    db: Db,
    Path(invitation_id): Path<String>,
) -> Handled {
    answer_invitation(user, db, &invitation_id, false).await
}

async fn answer_invitation(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    invitation_id: &str,
    accept: bool,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .answer_alliance_invitation(user_id, id(invitation_id)?, accept)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn circular_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<CircularRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let sent = database
        .send_alliance_circular(
            user_id,
            &AllianceCircularInput {
                command_id: input.command_id,
                subject: input.subject,
                text: input.text,
            },
        )
        .await
        .map_err(refuse)?;
    Ok(success(json!({
        "id": sent.id,
        "recipients": sent.recipients,
        "alreadySent": sent.already_sent
    })))
}

// ---------------------------------------------------------------------------
// Diplomacy
// ---------------------------------------------------------------------------

async fn operations(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user, database) = caller(&user, db)?;
    Ok(success(
        database.alliance_operations(user).await.map_err(refuse)?,
    ))
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum OperationsRequest {
    Orders {
        alliance_id: i32,
        war_id: i32,
        orders: String,
        previous: String,
    },
    Share {
        alliance_id: i32,
        report_id: i32,
        enabled: bool,
    },
    Publish {
        alliance_id: i32,
        enabled: bool,
    },
}

async fn change_operations(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<OperationsRequest>,
) -> Handled {
    let (user, db) = caller(&user, db)?;
    match body(payload)? {
        OperationsRequest::Orders {
            alliance_id,
            war_id,
            orders,
            previous,
        } => {
            db.set_alliance_orders(user, alliance_id, war_id, &orders, &previous)
                .await
        }
        OperationsRequest::Share {
            alliance_id,
            report_id,
            enabled,
        } => {
            db.share_alliance_intelligence(user, alliance_id, report_id, enabled)
                .await
        }
        OperationsRequest::Publish {
            alliance_id,
            enabled,
        } => {
            db.publish_alliance_relations(user, alliance_id, enabled)
                .await
        }
    }
    .map_err(refuse)?;
    Ok(done())
}

/// `relations` holds every pact and open war in one list; the details follow.
async fn diplomacy_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let view = database.alliance_diplomacy(user_id).await.map_err(refuse)?;
    let pacts = view
        .pacts
        .iter()
        .map(|pact| {
            json!({
                "allianceId": pact.alliance_id,
                "tag": pact.tag,
                "name": pact.name,
                "since": pact.since_unix
            })
        })
        .collect::<Vec<_>>();
    let relations = view
        .pacts
        .iter()
        .map(|pact| (&pact.tag, "pact"))
        .chain(
            view.wars
                .iter()
                .filter(|war| war.active)
                .map(|war| (&war.tag, "war")),
        )
        .map(|(tag, relation)| json!({ "allyTag": tag, "relation": relation }))
        .collect::<Vec<_>>();
    let wars = view
        .wars
        .iter()
        .map(|war| {
            json!({
                "id": war.id,
                "allianceId": war.alliance_id,
                "tag": war.tag,
                "name": war.name,
                "declaredByUs": war.declared_by_us,
                "declaration": war.declaration,
                "active": war.active,
                "destroyedByUs": war.destroyed_by_us,
                "destroyedByThem": war.destroyed_by_them,
                "battles": war.battles,
                "startedAt": war.started_at_unix,
                "endsAt": war.ends_at_unix,
                "endedAt": war.ended_at_unix,
                "endReason": war.end_reason,
                "result": match (war.active, war.won) {
                    (true, _) => None,
                    (false, None) => Some("draw"),
                    (false, Some(true)) => Some("won"),
                    (false, Some(false)) => Some("lost"),
                }
            })
        })
        .collect::<Vec<_>>();
    let proposals = view
        .proposals
        .iter()
        .map(|proposal| {
            json!({
                "id": proposal.id,
                "allianceId": proposal.alliance_id,
                "tag": proposal.tag,
                "name": proposal.name,
                "kind": proposal.kind,
                "incoming": proposal.incoming,
                "expiresAt": proposal.expires_at_unix
            })
        })
        .collect::<Vec<_>>();
    Ok(success(json!({
        "relations": relations,
        "pacts": pacts,
        "wars": wars,
        "proposals": proposals
    })))
}

async fn propose_pact_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<OtherAllianceRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let proposal_id = database
        .propose_alliance_pact(user_id, input.alliance_id)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "id": proposal_id })))
}

async fn end_pact_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Path(alliance_id): Path<String>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .end_alliance_pact(user_id, id(&alliance_id)?)
        .await
        .map_err(refuse)?;
    Ok(done())
}

async fn declare_war_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<OtherAllianceRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let war_id = database
        .declare_alliance_war(user_id, input.alliance_id, &input.message)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "id": war_id })))
}

async fn propose_peace_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<OtherAllianceRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let proposal_id = database
        .propose_alliance_peace(user_id, input.alliance_id)
        .await
        .map_err(refuse)?;
    Ok(success(json!({ "id": proposal_id })))
}

async fn accept_proposal_handler(
    user: AuthUser,
    db: Db,
    Path(proposal_id): Path<String>,
) -> Handled {
    answer_proposal(user, db, &proposal_id, true).await
}

async fn refuse_proposal_handler(
    user: AuthUser,
    db: Db,
    Path(proposal_id): Path<String>,
) -> Handled {
    answer_proposal(user, db, &proposal_id, false).await
}

async fn answer_proposal(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    proposal_id: &str,
    accept: bool,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .answer_alliance_proposal(user_id, id(proposal_id)?, accept)
        .await
        .map_err(refuse)?;
    Ok(done())
}

// ---------------------------------------------------------------------------
// Treasury
// ---------------------------------------------------------------------------

async fn treasury_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    Query(query): Query<TreasuryQuery>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let view = database
        .alliance_treasury(user_id, query.before, query.limit.unwrap_or(50))
        .await
        .map_err(refuse)?;
    let entries = view
        .entries
        .into_iter()
        .map(treasury_entry)
        .collect::<Vec<_>>();
    Ok(success(json!({
        "metal": view.metal,
        "crystal": view.crystal,
        "deuterium": view.deuterium,
        "mayWithdraw": view.may_withdraw,
        "depositRemaining": view.deposit_remaining,
        "withdrawalRemaining": view.withdrawal_remaining,
        "place": { "galaxy": view.place.0, "system": view.place.1, "position": view.place.2 },
        "deliveries": view.deliveries.into_iter().map(treasury_delivery).collect::<Vec<_>>(),
        "entries": entries
    })))
}

async fn deposit_handler(user: AuthUser, db: Db, payload: Body<TransferRequest>) -> Handled {
    transfer_resources(user, db, payload, TreasuryMove::Deposit).await
}

async fn withdraw_handler(user: AuthUser, db: Db, payload: Body<TransferRequest>) -> Handled {
    transfer_resources(user, db, payload, TreasuryMove::Withdrawal).await
}

/// The fleet has left. A member who may not see the treasury learns no more.
async fn transfer_resources(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    payload: Body<TransferRequest>,
    direction: TreasuryMove,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let input = body(payload)?;
    let delivery = database
        .move_alliance_treasury(
            user_id,
            direction,
            &TreasuryMoveInput {
                command_id: input.command_id,
                planet_id: input.planet_id,
                metal: input.metal,
                crystal: input.crystal,
                deuterium: input.deuterium,
                ships: CargoShips {
                    small_cargo: input.ships.small_cargo,
                    large_cargo: input.ships.large_cargo,
                },
            },
        )
        .await
        .map_err(refuse)?;
    let own = json!({
        "planetId": delivery.planet_id,
        "fleetId": delivery.fleet_id,
        "fuel": delivery.fuel_consumed,
        "returnsAt": delivery.returns_at_unix,
        "ships": {
            "small_cargo": delivery.ships.small_cargo,
            "large_cargo": delivery.ships.large_cargo
        }
    });
    Ok(success(
        json!({ "delivery": treasury_delivery(delivery), "fleet": own }),
    ))
}
