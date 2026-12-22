//! A player lets an MCP client in (MCP-001). The site shows what the client
//! asks for and sends the answer; the client then gets its tokens from
//! `app-mcp-gateway`.
//!
//! Both routes take the whole query the client came with and check all of it,
//! so nothing is kept between them and nothing the browser says is believed.

use std::sync::{Arc, OnceLock};

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::post;
use axum::{Extension, Router};
use platform_auth::LiveSession;
use platform_db::{McpClient, McpConsent, StaffError};
use platform_mcp::oauth::{
    host_of, is_local, redirect_uri_matches, AuthorizationRequest, Endpoints, Wanted,
};
use platform_policy::{Limit, Policy, Server, Taken};
use serde::Deserialize;
use serde_json::json;

use super::mcp::{refuse, universe_of};
use super::messages::{body, caller, Body, Db, Handled};
use crate::accounts::AccountRepository;
use crate::auth_guard::{refusal, require_recent_proof, AuthUser, AuthenticatedClaims};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::client_documents::{is_document_address, ClientDocuments};
use crate::rate_limit::RateLimits;
use crate::response::{service_unavailable, success, Rejection};

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("POST", "/api/mcp/oauth/check", ActorPolicy::Player),
    rule!("POST", "/api/mcp/oauth/approve", ActorPolicy::Player),
];

/// Documents of clients that one player may make this server fetch.
const FETCHES: Limit = Limit {
    calls: 10,
    seconds: 60,
};

pub fn router() -> Router {
    Router::new()
        .route("/api/mcp/oauth/check", post(check))
        .route("/api/mcp/oauth/approve", post(approve))
}

/// Where clients go, and what is known about them. The environment decides,
/// unless the router was given one.
#[derive(Clone)]
pub struct ClientAccess {
    pub endpoints: Option<Endpoints>,
    pub documents: Arc<ClientDocuments>,
}

impl ClientAccess {
    fn from_environment() -> &'static Self {
        static ACCESS: OnceLock<ClientAccess> = OnceLock::new();
        ACCESS.get_or_init(|| Self {
            endpoints: Endpoints::from_env().unwrap_or_else(|error| {
                tracing::error!(%error, "MCP clients cannot ask players for access");
                None
            }),
            documents: Arc::default(),
        })
    }
}

type Access = Option<Extension<ClientAccess>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckRequest {
    request: String,
}

/// What to show the player before the question.
async fn check(
    AuthUser(user): AuthUser,
    access: Access,
    Extension(accounts): Extension<AccountRepository>,
    limits: Option<Extension<RateLimits>>,
    payload: Body<CheckRequest>,
) -> Handled {
    let input = body(payload)?;
    let asked = Asked::read(&input.request, access, &accounts, limits, &user).await?;
    let returns_to = host_of(&asked.request.redirect_uri);
    let answer = |name: &str, value: &str| asked.request.answer(&asked.endpoints, name, value);
    let wanted = match asked.request.wanted(&asked.endpoints) {
        Ok(wanted) => wanted,
        // Only the client can put that right. The player goes back by hand, so
        // that a link to this site does not lead anywhere by itself.
        Err(problem) => {
            return Ok(private(json!({
                "problem": problem,
                "returnsTo": returns_to,
                "cancelUrl": answer("error", problem),
            })))
        }
    };
    let scopes: Vec<_> = platform_mcp::scopes(Server::Player)
        .iter()
        .filter(|(scope, _)| wanted.scopes.iter().any(|wanted| wanted == scope))
        .map(|(scope, description)| json!({"scope": scope, "description": description}))
        .collect();
    let id = &asked.client.client_id;
    Ok(private(json!({
        "client": {
            // As the client calls itself. Nobody has checked it.
            "name": asked.client.name,
            // The host that published the client's document, which is certain.
            "publishedBy": is_document_address(id).then(|| host_of(id)).flatten(),
        },
        "returnsTo": returns_to,
        // Any program on the player's machine can pretend to be this client.
        "local": is_local(&asked.request.redirect_uri),
        "scopes": scopes,
        "cancelUrl": answer("error", "access_denied"),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApproveRequest {
    request: String,
    /// The name the player saw. A client could change it in between.
    client_name: String,
    /// What the player left ticked.
    scopes: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
async fn approve(
    AuthenticatedClaims(claims): AuthenticatedClaims,
    AuthUser(user): AuthUser,
    session: Option<Extension<LiveSession>>,
    access: Access,
    Extension(accounts): Extension<AccountRepository>,
    limits: Option<Extension<RateLimits>>,
    Extension(db): Db,
    payload: Body<ApproveRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let universe_id = universe_of(&user)?;
    require_recent_proof(session.as_deref())?;
    let input = body(payload)?;
    let asked = Asked::read(&input.request, access, &accounts, limits, &user).await?;
    let Wanted {
        code_challenge,
        scopes,
    } = asked.request.wanted(&asked.endpoints).map_err(|_| {
        Rejection::from(refusal(
            StatusCode::BAD_REQUEST,
            "assistant_request_invalid",
            "The app sent an incomplete request",
        ))
    })?;
    if asked.client.name != input.client_name {
        return Err(refusal(
            StatusCode::CONFLICT,
            "assistant_changed",
            "The app has changed its name. Look at the request again.",
        )
        .into());
    }
    if !input.scopes.iter().all(|scope| scopes.contains(scope)) {
        return Err(refuse(StaffError::Invalid("scopes")));
    }
    let consent = McpConsent {
        client_id: asked.client.client_id.clone(),
        client_name: asked.client.name.clone(),
        redirect_uri: asked.request.redirect_uri.clone(),
        resource: asked.endpoints.resource.clone(),
        code_challenge,
        scopes: input.scopes,
    };
    if !is_document_address(&consent.client_id) {
        directory(&accounts)?
            .keep_mcp_client(&consent.client_id)
            .await
            .map_err(refuse)?;
    }
    let code = database
        .agree_to_mcp_client(user_id, universe_id, claims.auth_epoch, &consent)
        .await
        .map_err(refuse)?;
    Ok(private(json!({
        "redirectUrl": asked.request.answer(&asked.endpoints, "code", &code),
    })))
}

/// A request whose client exists and whose answer goes to an address of that
/// client.
struct Asked {
    endpoints: Endpoints,
    request: AuthorizationRequest,
    client: McpClient,
}

impl Asked {
    async fn read(
        query: &str,
        access: Access,
        accounts: &AccountRepository,
        limits: Option<Extension<RateLimits>>,
        user: &platform_auth::AuthUser,
    ) -> Result<Self, Rejection> {
        let access = access.map_or_else(
            || ClientAccess::from_environment().clone(),
            |Extension(access)| access,
        );
        let off = || {
            Rejection::from(refusal(
                StatusCode::FORBIDDEN,
                "assistants_off",
                "Apps cannot ask for access here",
            ))
        };
        let endpoints = access.endpoints.ok_or_else(off)?;
        let first = directory(accounts)?;
        let policy = first
            .mcp_policy()
            .await
            .map_err(refuse)?
            .ok_or_else(|| "there is no policy".to_string())
            .and_then(|version| Policy::read(&version.document))
            .map_err(|error| {
                tracing::error!(%error, "the MCP policy is not usable");
                Rejection::from(service_unavailable("Access for apps is unavailable"))
            })?;
        if !(policy.servers.player && policy.servers.oauth) {
            return Err(off());
        }
        // Until the client and its address are known, there is nobody to send
        // an answer to.
        let unknown = || {
            Rejection::from(refusal(
                StatusCode::BAD_REQUEST,
                "assistant_unknown",
                "This app is not known, or it asks to be answered at another address than its own",
            ))
        };
        let request = AuthorizationRequest::read(query).ok_or_else(unknown)?;
        let client = if is_document_address(&request.client_id) {
            match access.documents.known(&request.client_id) {
                Some(client) => Some(client),
                None => {
                    let Some(Extension(limits)) = limits else {
                        tracing::error!("the router has no rate limits");
                        return Err(service_unavailable("Access for apps is unavailable").into());
                    };
                    let key = format!(
                        "mcp-documents:{}:{}",
                        user.universe_id.unwrap_or_default(),
                        user.user_id
                    );
                    if let Taken::Refused { retry_after } =
                        limits.limiter().take(&key, FETCHES).await
                    {
                        return Err(crate::rate_limit::too_many(retry_after).into());
                    }
                    match access.documents.fetch(&request.client_id).await {
                        Ok(client) => Some(client),
                        Err(refusal) => {
                            tracing::info!(?refusal, "a client's document was not usable");
                            None
                        }
                    }
                }
            }
        } else {
            first
                .registered_mcp_client(&request.client_id)
                .await
                .map_err(refuse)?
        };
        let client = client
            .filter(|client| redirect_uri_matches(&client.redirect_uris, &request.redirect_uri))
            .ok_or_else(unknown)?;
        Ok(Self {
            endpoints,
            request,
            client,
        })
    }
}

fn directory(accounts: &AccountRepository) -> Result<&platform_db::Database, Rejection> {
    accounts.directory().map_err(|error| {
        tracing::error!(?error, "the database of the MCP policy cannot be reached");
        service_unavailable("Access for apps is unavailable").into()
    })
}

fn private(data: serde_json::Value) -> Response {
    let mut response = success(data);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
