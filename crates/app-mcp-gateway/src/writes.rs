//! Calls that change something: a repeated one acts once, and a staff tool
//! that needs a second person waits for one.

use axum::http::StatusCode;
use platform_db::{
    McpApproval, McpApprovalInput, McpCommandClaim, McpCommandStart, McpTarget, StaffError,
};
use platform_mcp::{Place, Tool, Wire};
use platform_policy::Server;
use rmcp::model::CallToolResult;
use serde_json::{json, Map, Value};

use crate::game::{Answer, Person};
use crate::gate::Visitor;
use crate::handler::{result, Calling, Known, Tools};

/// What became of a call that needs approval.
pub(crate) enum Asked {
    /// The request is stored, or was before. The call is on record as waiting.
    Stored(CallToolResult),
    /// The change would be refused, so nobody is asked.
    Refused(Answer),
}

fn conflict(error: &str) -> Answer {
    Answer {
        status: StatusCode::CONFLICT,
        body: json!({ "error": error }),
    }
}

const OTHER_CONTENT: &str =
    "This commandId was used for something else before. Choose a new one for a new thing";

fn failed(cause: &StaffError) -> Answer {
    tracing::error!(%cause, "a change through MCP could not be kept");
    Answer {
        status: StatusCode::from_u16(cause.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        body: json!({"error": cause.code()}),
    }
}

/// What a change of the staff is about: the table with its number.
fn target_table(route: &str) -> Option<McpTarget> {
    let of = |prefix: &str| route.starts_with(prefix);
    Some(match route {
        _ if of("/api/admin/users/:id") => McpTarget::Player,
        _ if of("/api/admin/planets/:id") => McpTarget::Planet,
        _ if of("/api/admin/fleets/:id") => McpTarget::Fleet,
        _ if of("/api/admin/chat/lines/:id") => McpTarget::ChatLine,
        _ if of("/api/admin/cases/:id") => McpTarget::Case,
        _ if of("/api/admin/anticheat/findings/:id") => McpTarget::Finding,
        _ if of("/api/admin/anticheat/appeals/:id") => McpTarget::Appeal,
        _ if of("/api/admin/bots/:id") => McpTarget::Bot,
        _ => return None,
    })
}

const SETTINGS_OF_ALL: &[&str] = &["/api/admin/settings", "/api/admin/status/incidents"];

impl Tools {
    /// The refusal of a staff change that would be about something on another
    /// shard than that of the account. Token, request and change are one
    /// transaction so far, so the assistant cannot do it; the admin pages can.
    /// It comes before anybody is asked for approval.
    pub(crate) async fn on_another_shard(&self, calling: &Calling<'_>) -> Option<Answer> {
        let Person::Staff { home, .. } = &calling.visitor.person else {
            return None;
        };
        let shards = &self.game().shards;
        if shards.only_shard().is_some() {
            return None;
        }
        let (route, arguments) = (calling.tool.route, calling.arguments);
        let refused = |status, code: &str, reason: &str| {
            Some(Answer {
                status,
                body: json!({"error": code, "reason": reason}),
            })
        };
        let elsewhere = || {
            refused(
                StatusCode::CONFLICT,
                "on_another_shard",
                "This is on another database server than your account. An assistant can change \
                 only what is on the same one. Nothing was done and nobody was asked. Use the \
                 admin pages for it",
            )
        };
        let unknown = |error: String| {
            tracing::warn!(%error, "the shard of a change is not known");
            refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "shard_unavailable",
                "A database server does not answer, so it is not known where this belongs. \
                 Nothing was done. Try again later",
            )
        };
        if SETTINGS_OF_ALL
            .iter()
            .any(|prefix| route.starts_with(prefix))
        {
            if home.shard_id == shards.first_shard().shard_id() {
                return None;
            }
            return refused(
                StatusCode::CONFLICT,
                "platform_wide",
                "This counts for all database servers and is changed on the first one, where \
                 your account is not. Nothing was done and nobody was asked. Use the admin pages \
                 for it",
            );
        }
        if let Some(universe_id) = arguments.get("universeId").and_then(Value::as_i64) {
            return match shards.shard_of_universe(universe_id).await {
                Ok(Some(shard)) if shard.shard_id() != home.shard_id => elsewhere(),
                Ok(_) => None,
                Err(error) => unknown(error.to_string()),
            };
        }
        let target = target_table(route)?;
        let id = calling
            .tool
            .params
            .iter()
            .find(|param| matches!(param.place, Place::Path(_)))
            .and_then(|param| arguments.get(param.name))
            .and_then(Value::as_i64)?;
        // Also if the number is there and at home, from before there were shards:
        // then it is not known which of the two is meant.
        for shard in shards.shards() {
            if shard.shard_id() == home.shard_id {
                continue;
            }
            match shard.database().has_mcp_target(target, id).await {
                Ok(true) => return elsewhere(),
                Ok(false) => {}
                Err(error) => return unknown(error.to_string()),
            }
        }
        None
    }

    /// Whether the command of a call came before. An id that is not valid is
    /// new: the call is refused for it later.
    pub(crate) async fn known(
        &self,
        tool: &Tool,
        visitor: &Visitor,
        arguments: &Map<String, Value>,
    ) -> Result<Known, StaffError> {
        let Some(id) = tool.command_id(arguments) else {
            return Ok(Known::New);
        };
        if tool.server == Server::Staff {
            let approval = visitor
                .records
                .mcp_approval_of_command(visitor.user_id, id)
                .await?;
            return Ok(approval.map_or(Known::New, |known| Known::Request(Box::new(known))));
        }
        let command = visitor
            .records
            .mcp_command(
                visitor.user_id,
                id,
                &tool.fingerprint(arguments),
                tool.takes_command,
            )
            .await?;
        Ok(command.map_or(Known::New, Known::Command))
    }

    /// A player's command. It runs if it is new, and otherwise answers what it
    /// answered before.
    pub(crate) async fn once(&self, calling: &Calling<'_>, known: Known) -> Answer {
        let Calling {
            tool,
            visitor,
            caller,
            arguments,
            call_id,
            ..
        } = *calling;
        let Some(id) = tool.command_id(arguments) else {
            return conflict("commandId");
        };
        if let Known::Command(claim) = known {
            return told(claim);
        }
        if tool.names_price {
            if let Err(answer) = self.price_is_right(calling).await {
                return answer;
            }
        }
        let command = McpCommandStart {
            user_id: visitor.user_id,
            command_id: id.to_string(),
            universe_id: caller.universe_id,
            call_id,
            client: caller.client.clone(),
            tool: tool.name.to_string(),
            fingerprint: tool.fingerprint(arguments),
            arguments: tool.arguments_for_log(arguments),
            repeatable: tool.takes_command,
        };
        match visitor.records.claim_mcp_command(&command).await {
            Ok(McpCommandClaim::New) => {}
            Ok(claim) => return told(claim),
            Err(cause) => return failed(&cause),
        }
        let answer = self.send(calling, &visitor.person).await;
        let (records, user_id) = (&visitor.records, visitor.user_id);
        let kept = match answer.status.as_u16() {
            status @ 200..=299 => {
                records
                    .finish_mcp_command(user_id, id, status, &answer.body)
                    .await
            }
            // Nothing happened, or the route itself remembers what did.
            400..=499 => records.drop_mcp_command(user_id, id).await,
            _ if tool.takes_command => records.drop_mcp_command(user_id, id).await,
            _ => records.lose_mcp_command(user_id, id).await,
        };
        if let Err(error) = kept {
            // The command counts as cut off, and is never run again blindly.
            tracing::error!(%error, call_id, "the end of an MCP command was not recorded");
        }
        answer
    }

    /// Whether the call names the price that the listing asks for, so that the
    /// limits of the policy were checked against the true amount. A listing
    /// never changes its price.
    async fn price_is_right(&self, calling: &Calling<'_>) -> Result<(), Answer> {
        let arguments = calling.arguments;
        let wire = Wire {
            method: "GET",
            target: format!("/api/marketplace/listings/{}", arguments["listingId"]),
            body: None,
        };
        let asked = self.game().send(&calling.visitor.person, &wire).await;
        let listing = asked.unwrap_or_else(|error| {
            tracing::error!(%error, "a listing could not be read");
            Answer {
                status: StatusCode::SERVICE_UNAVAILABLE,
                body: json!({"error": "The game could not answer"}),
            }
        });
        if !listing.status.is_success() {
            return Err(listing);
        }
        let wanted = &listing.body["data"]["listing"]["wanted"];
        if wanted["resource"] == arguments["payResource"]
            && wanted["amount"] == arguments["payAmount"]
        {
            Ok(())
        } else {
            Err(conflict(
                "The listing asks for another price than the one you named",
            ))
        }
    }

    /// Puts a staff call before a second person, after trying it out.
    pub(crate) async fn ask(&self, calling: &Calling<'_>, known: Known) -> Asked {
        let Calling {
            tool,
            visitor,
            caller,
            arguments,
            call_id,
            ..
        } = *calling;
        let approval = match known {
            Known::Request(approval) => {
                let same = approval.tool == tool.name
                    && approval.arguments.as_object().is_some_and(|asked| {
                        tool.fingerprint(asked) == tool.fingerprint(arguments)
                    });
                if !same {
                    return Asked::Refused(conflict(OTHER_CONTENT));
                }
                *approval
            }
            _ => match self.store(calling).await {
                Ok(approval) => approval,
                Err(answer) => return Asked::Refused(answer),
            },
        };
        let recorded = visitor
            .records
            .mcp_call_waits(call_id, approval.id, calling.milliseconds())
            .await;
        if let Err(error) = recorded {
            tracing::error!(%error, call_id, "the end of an MCP call was not recorded");
        }
        tracing::info!(
            approval = approval.id,
            user = caller.user_id,
            "a request waits for approval"
        );
        Asked::Stored(result(Answer {
            status: StatusCode::OK,
            body: json!({"data": {
                "approvalId": approval.id,
                "status": approval.status,
                "expiresAtUnix": approval.expires_at_unix,
                "decisionReason": approval.decision_reason,
                "outcome": approval.outcome,
                "answer": approval.answer,
            }}),
        }))
    }

    async fn store(&self, calling: &Calling<'_>) -> Result<McpApproval, Answer> {
        let Calling {
            tool,
            visitor,
            caller,
            arguments,
            ..
        } = *calling;
        let (Person::Staff { actor, home }, Some(permission), Some(id)) =
            (&visitor.person, tool.permission, tool.command_id(arguments))
        else {
            return Err(failed(&StaffError::SessionRequired));
        };
        let rehearsing = actor
            .rehearsing()
            .ok_or_else(|| failed(&StaffError::SessionRequired))?;
        let rehearsing = Person::Staff {
            actor: rehearsing,
            home: home.clone(),
        };
        let rehearsal = self.send(calling, &rehearsing).await;
        if !rehearsal.status.is_success() {
            return Err(rehearsal);
        }
        let input = McpApprovalInput {
            universe_id: rehearsal.body["data"]["target"]["universeId"].as_i64(),
            user_id: visitor.user_id,
            token_id: visitor.token_id,
            client: caller.client.clone(),
            address: actor.address().map(str::to_string),
            tool: tool.name.to_string(),
            permission: permission.as_str(),
            command_id: id.to_string(),
            arguments: Value::Object(arguments.clone()),
        };
        let approval = visitor
            .records
            .ask_for_mcp_approval(&input)
            .await
            .map_err(|cause| failed(&cause))?;
        // Another call with the same id was faster.
        if approval.tool != input.tool || approval.arguments != input.arguments {
            return Err(conflict(OTHER_CONTENT));
        }
        Ok(approval)
    }
}

fn told(claim: McpCommandClaim) -> Answer {
    match claim {
        McpCommandClaim::Done {
            http_status,
            answer,
        } => Answer {
            status: StatusCode::from_u16(http_status).unwrap_or(StatusCode::OK),
            body: answer,
        },
        McpCommandClaim::OtherContent => conflict(OTHER_CONTENT),
        McpCommandClaim::New | McpCommandClaim::Running => {
            conflict("This command is still running. Ask again in a moment with the same commandId")
        }
        McpCommandClaim::Unknown => conflict(
            "It is not known whether this command was carried out. Look at the game first; to do \
             it again, choose a new commandId",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Otherwise a new tool could change something on the wrong shard.
    #[test]
    fn the_target_of_every_staff_change_is_known() {
        for tool in platform_mcp::tools_of(Server::Staff).filter(|tool| tool.writes) {
            let known = SETTINGS_OF_ALL
                .iter()
                .any(|prefix| tool.route.starts_with(prefix))
                || tool.params.iter().any(|param| param.name == "universeId")
                || target_table(tool.route).is_some()
                // A new universe is made on the shard of the account.
                || tool.name == "create_universe";
            assert!(known, "{}", tool.name);
        }
    }
}
