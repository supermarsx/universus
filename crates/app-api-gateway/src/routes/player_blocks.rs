//! The player's own block list (MSG-005). Nobody else can see it.

use axum::extract::Path;
use axum::routing::{delete, get, post};
use axum::{Extension, Router};
use platform_db::{BlockScope, BlockTarget, PlayerBlockRow};
use serde::Deserialize;
use serde_json::{json, Value};

use super::messages::{body, caller, refuse, Body, Db, Handled};
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, not_found, success};

/// One of `blockedUserId` and `username`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreatePlayerBlockRequest {
    blocked_user_id: Option<i32>,
    username: Option<String>,
    scope: Option<String>,
    reason: Option<String>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/player-blocks", ActorPolicy::Player),
    rule!("POST", "/api/player-blocks", ActorPolicy::Player),
    rule!(
        "DELETE",
        "/api/player-blocks/:target_identifier",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/player-blocks", get(list_player_blocks_handler))
        .route("/api/player-blocks", post(create_player_block_handler))
        .route(
            "/api/player-blocks/:target_identifier",
            delete(delete_player_block_handler),
        )
}

fn payload(block: &PlayerBlockRow) -> Value {
    json!({
        "blockedUserId": block.blocked_user_id,
        "username": block.username,
        "scope": block.scope,
        "reason": block.reason
    })
}

async fn list_player_blocks_handler(AuthUser(user): AuthUser, Extension(database): Db) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    let blocks = database.list_player_blocks(user_id).await.map_err(refuse)?;
    Ok(success(blocks.iter().map(payload).collect::<Vec<_>>()))
}

async fn create_player_block_handler(
    AuthUser(user): AuthUser,
    Extension(database): Db,
    request: Body<CreatePlayerBlockRequest>,
) -> Handled {
    let input = body(request)?;
    let target = match (input.blocked_user_id, input.username.as_deref()) {
        (Some(id), _) => BlockTarget::Id(id),
        (None, Some(name)) if !name.contains('\0') => BlockTarget::Username(name),
        _ => return Err(bad_request("blockedUserId or username is required").into()),
    };
    let scope = BlockScope::parse(input.scope.as_deref().unwrap_or("all"))
        .ok_or_else(|| bad_request("scope must be all, chat or messages"))?;
    let (user_id, database) = caller(&user, database)?;
    let block = database
        .block_player(user_id, target, scope, input.reason.as_deref())
        .await
        .map_err(refuse)?;
    Ok(success(payload(&block)))
}

/// By number or by name. A name can consist of digits only, so a number that is
/// not in the list is tried as a name.
async fn delete_player_block_handler(
    AuthUser(user): AuthUser,
    Path(target): Path<String>,
    Extension(database): Db,
) -> Handled {
    let (user_id, database) = caller(&user, database)?;
    if let Ok(id) = target.parse() {
        if database
            .unblock_player(user_id, BlockTarget::Id(id))
            .await
            .map_err(refuse)?
        {
            return Ok(success(json!({ "unblocked": true })));
        }
    }
    if !target.contains('\0')
        && database
            .unblock_player(user_id, BlockTarget::Username(&target))
            .await
            .map_err(refuse)?
    {
        return Ok(success(json!({ "unblocked": true })));
    }
    Err(not_found("Block not found").into())
}
