//! Who is calling. Runs before anything of the request is read.

use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};

use app_admin_api::routing::HomeShard;
use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::terms::require_conditions;
use axum_08::body::Body;
use axum_08::extract::{ConnectInfo, Request, State};
use axum_08::http::{header, Extensions, HeaderMap, HeaderValue, StatusCode};
use axum_08::middleware::Next;
use axum_08::response::{IntoResponse, Response};
use platform_auth::{Claims, FORWARDED_FOR_HEADER, TOKEN_PURPOSE_ACCESS};
use platform_db::{mcp_token_universe, Database, McpCaller, McpServerKind, StaffActor};
use platform_mcp::oauth::Endpoints;
use platform_mcp::Caller;
use platform_policy::{Limit, Server, Taken};
use serde_json::json;

use crate::game::{Game, Person};
use crate::SERVICE_NAME;

/// Requests of one address, whoever they are for. Every one of them looks a
/// token up.
const PER_ADDRESS: Limit = Limit {
    calls: 1_200,
    seconds: 60,
};

#[derive(Clone)]
pub struct Gate {
    pub server: Server,
    pub game: Arc<Game>,
}

/// The person behind a request, as [`check_token`] found them.
#[derive(Clone)]
pub(crate) struct Visitor {
    pub token_id: i64,
    pub user_id: i32,
    pub caller: Caller,
    pub person: Person,
    /// Where the calls of this person are recorded.
    pub records: Database,
    /// Whether a client asked the player for this access, so that it can ask
    /// for more.
    pub connected: bool,
    /// The scope a call of such a client lacked. Set while the request runs.
    pub missing_scope: Arc<OnceLock<&'static str>>,
}

pub(crate) fn refuse(status: StatusCode, code: &str) -> Response {
    let mut response = (
        status,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        json!({"error": code}).to_string(),
    )
        .into_response();
    if status == StatusCode::UNAUTHORIZED {
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer realm=\"universus-mcp\""),
        );
    }
    response
}

pub(crate) fn unavailable(cause: &str) -> Response {
    tracing::error!(%cause, "an MCP token could not be checked");
    refuse(StatusCode::SERVICE_UNAVAILABLE, "unavailable")
}

pub(crate) async fn readiness(game: &Game) -> Response {
    match game.ready().await {
        Ok(()) => "ok".into_response(),
        Err(cause) => unavailable(&cause.to_string()),
    }
}

/// Counts a request for its address, whatever it is about.
pub(crate) async fn count_address(game: &Game, address: Option<&str>) -> Result<(), Response> {
    let key = format!("mcp:address:{}", address.unwrap_or("unknown"));
    count(game, &key, PER_ADDRESS).await
}

pub(crate) async fn count(game: &Game, key: &str, limit: Limit) -> Result<(), Response> {
    match game.limiter.take(key, limit).await {
        Taken::Granted(_) => Ok(()),
        Taken::Refused { retry_after } => {
            let mut response = (
                StatusCode::TOO_MANY_REQUESTS,
                [
                    (header::CONTENT_TYPE, "application/json"),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                json!({"error":"rate_limited", "retryAfterSeconds":retry_after}).to_string(),
            )
                .into_response();
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(retry_after));
            Err(response)
        }
    }
}

/// Tells a client where to ask for access (RFC 6750, RFC 9728).
fn challenge(response: &mut Response, endpoints: &Endpoints, error: Option<&str>, scope: &str) {
    let error = error.map_or_else(String::new, |error| format!("error=\"{error}\", "));
    let value = format!(
        "Bearer realm=\"universus-mcp\", {error}scope=\"{scope}\", resource_metadata=\"{}\"",
        endpoints.resource_metadata
    );
    match HeaderValue::from_str(&value) {
        Ok(value) => {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, value);
        }
        Err(error) => tracing::error!(%error, "the challenge could not be written"),
    }
}

/// Every scope there is: which of them the client gets is up to the player.
fn all_scopes() -> String {
    platform_mcp::scopes(Server::Player)
        .iter()
        .map(|(scope, _)| *scope)
        .collect::<Vec<_>>()
        .join(" ")
}

pub async fn check_token(State(gate): State<Gate>, request: Request<Body>, next: Next) -> Response {
    let had_token = request.headers().contains_key(header::AUTHORIZATION);
    let (mut response, missing_scope) = answer(&gate, request, next).await;
    if gate.server == Server::Staff
        || (missing_scope.is_none() && response.status() != StatusCode::UNAUTHORIZED)
    {
        return response;
    }
    match gate.game.client_access().await {
        Ok(Some(endpoints)) => match missing_scope {
            Some(scope) => {
                let mut response = refuse(StatusCode::FORBIDDEN, "insufficient_scope");
                challenge(&mut response, endpoints, Some("insufficient_scope"), scope);
                response
            }
            None => {
                let error = had_token.then_some("invalid_token");
                challenge(&mut response, endpoints, error, &all_scopes());
                response
            }
        },
        Ok(None) => response,
        Err(cause) => {
            tracing::error!(%cause, "clients are not told where to ask for access");
            response
        }
    }
}

/// The answer, and the scope that a client could ask the player for.
async fn answer(
    gate: &Gate,
    mut request: Request<Body>,
    next: Next,
) -> (Response, Option<&'static str>) {
    let address = client_address(&gate.game, request.extensions(), request.headers()).await;
    if let Err(refusal) = count_address(&gate.game, address.as_deref()).await {
        return (refusal, None);
    }
    // Only the header. A token in the address would end up in logs, so it is
    // not accepted there.
    let secret = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)
        .map(str::to_string);
    let visitor = match secret {
        None => Err(refuse(StatusCode::UNAUTHORIZED, "token_required")),
        Some(secret) => match gate.server {
            Server::Player => player(&gate.game, &secret).await,
            Server::Staff => staff(&gate.game, &secret, address).await,
        },
    };
    match visitor {
        Ok(visitor) => {
            // What comes next has no use for the token, and might log headers.
            request.headers_mut().remove(header::AUTHORIZATION);
            let missing_scope = visitor.missing_scope.clone();
            request.extensions_mut().insert(Arc::new(visitor));
            let response = next.run(request).await;
            (response, missing_scope.get().copied())
        }
        Err(refusal) => (refusal, None),
    }
}

/// The address a trusted proxy reports, or that of the peer. Takes no request,
/// because a body cannot be shared between threads.
pub(crate) fn client_address<'a>(
    game: &'a Game,
    extensions: &Extensions,
    headers: &HeaderMap,
) -> impl std::future::Future<Output = Option<String>> + 'a {
    let peer = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(peer)| peer.ip());
    let forwarded: Vec<String> = headers
        .get_all(FORWARDED_FOR_HEADER)
        .iter()
        .map(|value| value.to_str().unwrap_or_default().to_string())
        .collect();
    async move {
        let address = game
            .proxies
            .client_address(peer?, forwarded.iter().map(String::as_str))
            .await;
        Some(address.to_string())
    }
}

fn invalid() -> Response {
    refuse(StatusCode::UNAUTHORIZED, "token_invalid")
}

fn visitor(
    found: &McpCaller,
    roles: Vec<String>,
    permissions: Vec<String>,
    person: Person,
    records: Database,
) -> Visitor {
    Visitor {
        token_id: found.token_id,
        user_id: found.user_id,
        caller: Caller {
            universe_id: found.universe_id,
            user_id: i64::from(found.user_id),
            token_id: Some(found.token_id),
            roles,
            scopes: found.scopes.iter().cloned().collect(),
            permissions,
            client: None,
        },
        person,
        records,
        connected: found.resource.is_some(),
        missing_scope: Arc::default(),
    }
}

async fn player(game: &Game, secret: &str) -> Result<Visitor, Response> {
    let universe_id = mcp_token_universe(McpServerKind::Player, secret).ok_or_else(invalid)?;
    let accounts: AccountRepository = game
        .accounts
        .for_universe(universe_id)
        .await
        .map_err(|error| unavailable(&format!("{error:?}")))?
        .ok_or_else(invalid)?;
    let database = accounts
        .durable()
        .map_err(|error| unavailable(&format!("{error:?}")))?
        .clone();
    let found = database
        .live_mcp_token(McpServerKind::Player, secret)
        .await
        .map_err(|error| unavailable(&error.to_string()))?
        .ok_or_else(invalid)?;
    // What a player allowed a client counts for the address it was allowed for,
    // and only while clients may ask at all.
    if let Some(resource) = &found.resource {
        let access = game
            .client_access()
            .await
            .map_err(|error| unavailable(&error))?;
        if access.is_none_or(|endpoints| endpoints.resource != *resource) {
            return Err(invalid());
        }
    }
    // The same two conditions as for a session (`BearerToken` of the gateway).
    if found.session.restricted {
        return Err(refuse(StatusCode::FORBIDDEN, "account_restricted"));
    }
    if let Err(refusal) = require_conditions(&found.session) {
        let status = axum::response::IntoResponse::into_response(refusal)
            .status()
            .as_u16();
        return Err(refuse(
            StatusCode::from_u16(status).unwrap_or(StatusCode::FORBIDDEN),
            "terms_or_verification_outstanding",
        ));
    }
    let claims = Claims {
        iss: SERVICE_NAME.to_string(),
        aud: vec!["app-api-gateway".to_string()],
        sub: found.user_id.to_string(),
        username: found.username.clone(),
        email: Some(found.email.clone()),
        // Whatever roles the account has: this is the server for players.
        role: "player".to_string(),
        universe_id: Some(found.universe_id),
        exp: found.expires_at_unix,
        iat: 0,
        jti: format!("mcp.{}", found.token_id),
        purpose: TOKEN_PURPOSE_ACCESS.to_string(),
        scopes: Vec::new(),
        sid: None,
        auth_epoch: found.auth_epoch,
    };
    let person = Person::Player {
        accounts,
        claims: Box::new(claims),
        session: Box::new(found.session.clone()),
    };
    Ok(visitor(
        &found,
        vec!["player".to_string()],
        Vec::new(),
        person,
        database,
    ))
}

async fn staff(game: &Game, secret: &str, address: Option<String>) -> Result<Visitor, Response> {
    let universe_id = mcp_token_universe(McpServerKind::Staff, secret).ok_or_else(invalid)?;
    let shard = game
        .shards
        .shard_of_universe(universe_id)
        .await
        .map_err(|error| unavailable(&error.to_string()))?
        .ok_or_else(invalid)?;
    let home = HomeShard {
        shard_id: shard.shard_id().to_string(),
        database: shard.database().clone(),
    };
    let found = home
        .database
        .live_mcp_token(McpServerKind::Staff, secret)
        .await
        .map_err(|error| unavailable(&error.to_string()))?
        .ok_or_else(invalid)?;
    let actor = StaffActor::mcp(found.user_id, found.token_id, address);
    let access = home
        .database
        .staff_access(&actor)
        .await
        .map_err(|error| unavailable(&error.to_string()))?
        .filter(|access| access.is_staff())
        .ok_or_else(invalid)?;
    if !access.address_allowed {
        return Err(refuse(StatusCode::FORBIDDEN, "address_not_allowed"));
    }
    Ok(visitor(
        &found,
        access.roles.clone(),
        access.permission_names(),
        Person::Staff {
            actor,
            home: home.clone(),
        },
        home.database,
    ))
}
