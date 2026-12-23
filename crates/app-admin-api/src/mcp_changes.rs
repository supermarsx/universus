//! Approved changes on another shard than that of the request (MCP-011).
//!
//! Step 284 has the protocol. [`go_on`] does whatever is still to be done, no
//! matter where it stopped: right after the approval, or later in [`watch`].
//! Several may do so at once; the receipt lets only one change happen.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use platform_db::{
    ChangeElsewhere, McpApproval, McpApprovalElsewhere, McpChangeEnd, Shard, StaffActor,
    StaffError, StaffScope,
};
use platform_mcp::Wire;
use serde_json::Value;
use tower::ServiceExt;

use crate::mcp_approvals::{requester, still_wanted};
use crate::mcp_places::{place_of_request, NoPlace};
use crate::routing::{HomeShard, SHARD_HEADER};
use crate::state::AppState;

/// An approval that is this old was not just made: whoever made it has stopped.
const LEFT_BEHIND: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_secs(10);
/// Then a shard counts as one that does not answer.
const ROUTE_TIME: Duration = Duration::from_secs(20);
/// The player moved while the change was about to begin. Never an outcome that
/// is shown.
const MOVED: &str = "player_moved";
/// What the route of a tool answered.
pub(crate) struct Answer {
    pub status: StatusCode,
    pub data: Value,
    pub code: String,
}

/// Sends the request of a tool through this API for the owner of a token, whose
/// account is on the shard of `state`.
pub(crate) async fn send(
    state: &AppState,
    shard_id: &str,
    actor: StaffActor,
    wire: &Wire,
) -> Result<Answer, StaffError> {
    let broken = |cause: String| StaffError::Database(format!("a tool could not run: {cause}"));
    let mut request = Request::builder()
        .method(wire.method)
        .uri(&wire.target)
        .header(header::CONTENT_TYPE, "application/json")
        .header(SHARD_HEADER, shard_id)
        .body(match &wire.body {
            Some(body) => Body::from(body.to_string()),
            None => Body::empty(),
        })
        .map_err(|cause| broken(cause.to_string()))?;
    request.extensions_mut().insert(actor);
    request.extensions_mut().insert(HomeShard {
        shard_id: state.shard_id.clone(),
        database: state.database.clone(),
    });
    let answer = async {
        let response = match crate::build_router(state.clone()).oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        let status = response.status();
        let bytes = hyper::body::to_bytes(response.into_body())
            .await
            .map_err(|cause| broken(cause.to_string()))?;
        let mut body: Value =
            serde_json::from_slice(&bytes).map_err(|cause| broken(cause.to_string()))?;
        Ok(Answer {
            status,
            data: body["data"].take(),
            code: body["error"].as_str().unwrap_or_default().to_string(),
        })
    };
    if state.router.only_shard().is_some() {
        return answer.await;
    }
    tokio::time::timeout(ROUTE_TIME, answer)
        .await
        .map_err(|_| broken(format!("shard {shard_id} does not answer")))?
}

fn no_answer(cause: NoPlace) -> StaffError {
    StaffError::Database(match cause {
        NoPlace::Unavailable(cause) => cause,
        other => other.code().to_string(),
    })
}

/// Brings a running change to its end and returns the request as it is then. An
/// error means that nobody knows yet: it is still running.
pub async fn go_on(state: &AppState, id: i64) -> Result<McpApproval, StaffError> {
    let ended = bring_to_its_end(state, id).await;
    if ended.is_err() {
        // One of them may be stopped. Then others need not find out by waiting.
        for shard in state.router.shards() {
            shard.suspect().await;
        }
    }
    ended
}

async fn bring_to_its_end(state: &AppState, id: i64) -> Result<McpApproval, StaffError> {
    // A move of the player costs one more round.
    for _ in 0..3 {
        let approval = state
            .database
            .mcp_approval(&StaffScope::Everywhere, id)
            .await?;
        let change = match &approval.elsewhere {
            Some(change) if approval.status == "running" => change.clone(),
            _ => return Ok(approval),
        };
        let there = state.router.shard(&change.target_shard_id).ok_or_else(|| {
            StaffError::Database(format!(
                "shard {} is not configured",
                change.target_shard_id
            ))
        })?;
        state
            .router
            .usable(there)
            .await
            .map_err(|cause| StaffError::Database(cause.to_string()))?;
        let mut moved_to = None;
        let end = match there.database().mcp_change_end(&change.change_id).await? {
            Some(end) => end,
            None => {
                // Only a receipt says that the change was made, and it is not
                // overwritten. The code is for a success that left none.
                let refusal = attempt(state, &approval, &change, &mut moved_to)
                    .await?
                    .unwrap_or_else(|| "command_id_reused".to_string());
                there
                    .database()
                    .give_up_mcp_change(&state.shard_id, &approval, &change.change_id, &refusal)
                    .await?
            }
        };
        if !end.done && end.outcome.as_deref() == Some(MOVED) {
            if let Some(place) = new_place(state, &approval, moved_to).await? {
                state
                    .database
                    .move_mcp_change(id, &change.change_id, place.shard_id())
                    .await?;
                continue;
            }
        }
        let end = match end.outcome.as_deref() {
            Some(MOVED) => McpChangeEnd {
                outcome: Some("not_found".to_string()),
                ..end
            },
            _ => end,
        };
        state
            .database
            .finish_mcp_change(id, &change.change_id, &end)
            .await?;
        tracing::info!(approval = id, done = end.done, outcome = ?end.outcome,
            shard_id = %change.target_shard_id, "a change on another shard has ended");
    }
    state
        .database
        .mcp_approval(&StaffScope::Everywhere, id)
        .await
}

/// Known from this round, or asked for after a crash. `None`: there is none.
async fn new_place(
    state: &AppState,
    approval: &McpApproval,
    known: Option<Arc<Shard>>,
) -> Result<Option<Arc<Shard>>, StaffError> {
    if known.is_some() {
        return Ok(known);
    }
    let Some((_, tool, _)) = requester(approval) else {
        return Ok(None);
    };
    match place_of_request(&state.router, &state.shard_id, tool, approval).await {
        Ok(place) => Ok(Some(place)),
        Err(NoPlace::Gone) => Ok(None),
        Err(cause) => Err(no_answer(cause)),
    }
}

/// Makes the change. `None` if it is done, otherwise why it is not to be. Both
/// people are looked at again, in the transaction of the change as well.
async fn attempt(
    state: &AppState,
    approval: &McpApproval,
    change: &McpApprovalElsewhere,
    moved_to: &mut Option<Arc<Shard>>,
) -> Result<Option<String>, StaffError> {
    let refused = |code: &str| Ok(Some(code.to_string()));
    if change.late {
        return refused("not_done_in_time");
    }
    let Some((actor, tool, wire)) = requester(approval) else {
        return refused("requester_lost_access");
    };
    let place = match place_of_request(&state.router, &state.shard_id, tool, approval).await {
        Ok(place) => place,
        Err(cause) if cause.may_pass() => return Err(no_answer(cause)),
        Err(cause) => return refused(cause.code()),
    };
    if place.shard_id() != change.target_shard_id {
        *moved_to = Some(place);
        return refused(MOVED);
    }
    if !still_wanted(state, approval, tool).await? {
        return refused("requester_lost_access");
    }
    let approver_home = state
        .router
        .shard_of_universe_now(change.approver_universe_id)
        .await
        .map_err(|cause| StaffError::Database(cause.to_string()))?;
    let (Some(approver), Some(approver_home)) = (approval.decided_by, approver_home) else {
        return refused("approver_lost_access");
    };
    let mut by = StaffActor::approver(approver, change.approver_proof_at.clone());
    if approver_home.shard_id() != place.shard_id() {
        by = by.visiting(approver_home.shard_id(), approver_home.database());
    }
    let about = ChangeElsewhere {
        change_id: change.change_id.clone(),
        home_shard_id: state.shard_id.clone(),
        tool: approval.tool.clone(),
        universe_id: approval.universe_id,
    };
    let actor = actor
        .approved_elsewhere(approval.id, by, about)
        .ok_or(StaffError::SessionRequired)?;
    let answer = send(state, place.shard_id(), actor, &wire).await?;
    if answer.status.is_success() {
        Ok(None)
    } else if answer.status.is_server_error() {
        Err(StaffError::Database(format!(
            "a change on shard {} did not end: {}",
            place.shard_id(),
            answer.code
        )))
    } else {
        Ok(Some(answer.code))
    }
}

/// Goes on with every change that somebody left behind, once. Returns how many
/// have ended.
pub async fn finish_left_behind(state: &AppState, older_than: Duration) -> usize {
    let mut ended = 0;
    for shard in state.router.shards() {
        if state.router.usable(shard).await.is_err() {
            continue;
        }
        let home = state.on(shard.shard_id(), shard.database().clone());
        let left = match home.database.unfinished_mcp_changes(older_than).await {
            Ok(left) => left,
            Err(cause) => {
                tracing::warn!(%cause, shard_id = %shard.shard_id(), "running changes are not known");
                shard.suspect().await;
                continue;
            }
        };
        for id in left {
            match go_on(&home, id).await {
                Ok(approval) if approval.status != "running" => ended += 1,
                Ok(_) => {}
                Err(cause) => {
                    tracing::warn!(%cause, approval = id, shard_id = %shard.shard_id(),
                        "a change on another shard is still running");
                }
            }
        }
    }
    ended
}

/// The same for as long as the service runs.
pub async fn watch(state: AppState) {
    loop {
        finish_left_behind(&state, LEFT_BEHIND).await;
        tokio::time::sleep(PAUSE).await;
    }
}
