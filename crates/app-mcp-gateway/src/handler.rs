//! The MCP side: what is in the list, and what happens to a call.

use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use platform_db::{McpCallStart, McpServerKind};
use platform_mcp::{
    find_tool, is_listed, judge_call, mark_untrusted, tools_of, Caller, Tool as GameTool, Verdict,
    NOTICE,
};
use platform_policy::{Effect, Server};
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{json, Map, Value};

use crate::game::{Answer, Game};
use crate::gate::Visitor;

const PLAYER_INSTRUCTIONS: &str = "Reads the Universus account of the player who made the token: \
planets, research, fleets, reports, messages, alliance and marketplace. It cannot change \
anything. Start with list_planets.";
const STAFF_INSTRUCTIONS: &str = "Reads the administration of Universus with the rights of the \
staff member who made the token. It cannot change anything. Every call is on record under their \
name.";

#[derive(Clone)]
pub struct Tools {
    server: Server,
    game: Arc<Game>,
}

impl Tools {
    pub fn new(server: Server, game: Arc<Game>) -> Self {
        Self { server, game }
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// The person of this request, with the name their client gives itself.
fn visitor(context: &RequestContext<RoleServer>) -> Result<(Arc<Visitor>, Caller), ErrorData> {
    let visitor = context
        .extensions
        .get::<axum_08::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Arc<Visitor>>())
        .cloned()
        .ok_or_else(|| ErrorData::internal_error("the caller is not known", None))?;
    let client = context
        .client_info()
        .map(|client| {
            client
                .name
                .chars()
                .filter(|letter| !letter.is_control())
                .take(100)
                .collect::<String>()
        })
        .filter(|name| !name.trim().is_empty());
    let caller = Caller {
        client,
        ..visitor.caller.clone()
    };
    Ok((visitor, caller))
}

fn listed(tool: &GameTool) -> Tool {
    Tool::new(tool.name, tool.description, Arc::new(tool.input_schema())).with_annotations(
        ToolAnnotations::new()
            .read_only(!tool.marks)
            .destructive(false)
            .idempotent(true)
            .open_world(false),
    )
}

impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        let (name, instructions) = match self.server {
            Server::Player => ("universus-player", PLAYER_INSTRUCTIONS),
            Server::Staff => ("universus-staff", STAFF_INSTRUCTIONS),
        };
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(name, env!("CARGO_PKG_VERSION")))
            .with_instructions(format!("{instructions}\n\n{NOTICE}"))
    }

    async fn list_tools(
        &self,
        _page: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let (_, caller) = visitor(&context)?;
        let (_, policy) = self.game.policy().await.map_err(|cause| {
            tracing::error!(%cause, "the MCP policy cannot be read: nothing is allowed");
            ErrorData::internal_error("The policy of this server is unavailable", None)
        })?;
        let now = now_unix();
        let tools = tools_of(self.server)
            .filter(|tool| is_listed(&policy, tool, &caller, now))
            .map(listed)
            .collect();
        let mut result = ListToolsResult::with_all_items(tools);
        // Another person has another list, and the policy can change any time.
        result.ttl_ms = Some(0);
        result.cache_scope = Some(CacheScope::Private);
        Ok(result)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let (visitor, caller) = visitor(&context)?;
        self.call(
            &visitor,
            &caller,
            &request.name,
            &request.arguments.unwrap_or_default(),
        )
        .await
        .map(Into::into)
    }
}

impl Tools {
    async fn call(
        &self,
        visitor: &Visitor,
        caller: &Caller,
        name: &str,
        arguments: &Map<String, Value>,
    ) -> Result<CallToolResult, ErrorData> {
        let started = Instant::now();
        let tool = find_tool(self.server, name);
        let refused = |reason| Verdict {
            effect: Effect::Deny,
            reason,
            rule: None,
            problem: None,
            retry_after: None,
        };
        let (version, verdict, receipts) = match (tool, self.game.policy().await) {
            (_, Err(cause)) => {
                tracing::error!(%cause, "the MCP policy cannot be read: nothing is allowed");
                (None, refused("policy_unreadable"), Vec::new())
            }
            (None, Ok((version, _))) => (Some(version), refused("unknown_tool"), Vec::new()),
            (Some(tool), Ok((version, policy))) => {
                let (verdict, receipts) = judge_call(
                    &policy,
                    &self.game.limiter,
                    tool,
                    caller,
                    arguments,
                    now_unix(),
                )
                .await;
                (Some(version), verdict, receipts)
            }
        };
        let record = McpCallStart {
            server: match self.server {
                Server::Player => McpServerKind::Player,
                Server::Staff => McpServerKind::Staff,
            },
            universe_id: caller.universe_id,
            user_id: visitor.user_id,
            token_id: visitor.token_id,
            client: caller.client.clone(),
            // A name that is no tool could be anything, so it is not kept.
            tool: tool.map_or("unknown", |tool| tool.name).to_string(),
            arguments: tool.map_or_else(|| json!({}), |tool| tool.arguments_for_log(arguments)),
            decision: verdict.decision(),
            reason: verdict.reason.to_string(),
            rule_id: verdict.rule.clone(),
            policy_version: version,
        };
        let call_id = match visitor.records.begin_mcp_call(&record).await {
            Ok(call_id) => call_id,
            Err(error) => {
                tracing::error!(%error, "an MCP call was refused because it cannot be recorded");
                self.game.limiter.give_back(receipts).await;
                return Err(ErrorData::internal_error(
                    "This server is unavailable",
                    None,
                ));
            }
        };
        if let ("scope", Some(tool), true) = (verdict.reason, tool, visitor.connected) {
            // The gate turns the answer into one that says what to ask for.
            let _ = visitor.missing_scope.set(tool.scope);
        }
        let (Some(tool), true) = (tool, verdict.allowed()) else {
            return refusal(&verdict);
        };
        let answer = match tool.target(arguments) {
            Ok(target) => self.game.get(&visitor.person, &target).await,
            Err(problem) => Err(problem),
        }
        .unwrap_or_else(|error| {
            tracing::error!(%error, tool = tool.name, "an MCP call failed");
            Answer {
                status: axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                body: json!({"error": "The game could not answer"}),
            }
        });
        let status = answer.status.as_u16();
        // Nothing was read, so it was no use of the rate either.
        if matches!(status, 429 | 503) {
            self.game.limiter.give_back(receipts).await;
        }
        let duration = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
        if let Err(error) = visitor
            .records
            .finish_mcp_call(call_id, status, duration)
            .await
        {
            tracing::error!(%error, call_id, "the end of an MCP call was not recorded");
        }
        Ok(result(answer))
    }
}

/// A tool that is not for the caller looks like one that does not exist. What
/// the caller can do something about is said.
fn refusal(verdict: &Verdict) -> Result<CallToolResult, ErrorData> {
    let text = match (verdict.reason, &verdict.problem, verdict.retry_after) {
        ("arguments", Some(problem), _) => format!("The arguments are not valid: {problem}."),
        ("rate", _, Some(seconds)) => {
            format!("Too many calls. Try again in {seconds} seconds.")
        }
        _ if verdict.effect == Effect::NeedsApproval => {
            "This call needs the approval of a person, which cannot be asked for yet.".to_string()
        }
        _ => {
            return Err(ErrorData::invalid_params(
                "This tool is not available",
                Some(json!({"reason": "tool_not_available"})),
            ))
        }
    };
    Ok(CallToolResult::error(vec![ContentBlock::text(text)]))
}

fn result(answer: Answer) -> CallToolResult {
    let succeeded = answer.status.is_success();
    let data = match answer.body {
        Value::Object(mut body) if succeeded && body.contains_key("data") => {
            body.remove("data").unwrap_or_default()
        }
        body => body,
    };
    let data = if succeeded {
        data
    } else {
        json!({"httpStatus": answer.status.as_u16(), "answer": data})
    };
    let structured = json!({"notice": NOTICE, "data": mark_untrusted(data)});
    // The notice is a part of its own, so that it stands before the data for
    // clients that only show texts.
    let mut result = CallToolResult::success(vec![
        ContentBlock::text(NOTICE),
        ContentBlock::text(structured["data"].to_string()),
    ]);
    result.structured_content = Some(structured);
    result.is_error = Some(!succeeded);
    result
}
