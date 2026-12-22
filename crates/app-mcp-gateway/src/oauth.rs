//! Where MCP clients register and fetch their tokens (MCP-001). The question to
//! the player is asked by the site; `platform_mcp::oauth` has the rules and
//! `platform_db` the records.
//!
//! Clients have no secret, so what counts is what they show: the code with the
//! verifier behind it, or a refresh token. Nothing here depends on cookies, and
//! no answer allows a page of another site to read it.

use std::sync::Arc;

use axum_08::body::{to_bytes, Body};
use axum_08::extract::{Request, State};
use axum_08::http::{header, StatusCode};
use axum_08::response::{IntoResponse, Response};
use axum_08::routing::{get, post};
use axum_08::Router;
use platform_db::{
    mcp_grant_universe, mcp_token_universe, Database, McpCodeProof, McpGrantedTokens,
    McpServerKind, ACCESS_TOKEN_SECONDS,
};
use platform_mcp::oauth::{
    challenge_of, host_of, is_redirect_uri, parameters, shown_name, Endpoints,
};
use platform_policy::{Limit, Server};
use serde_json::{json, Value};

use crate::game::Game;
use crate::gate::{client_address, count, count_address, unavailable};

/// Every client address registers itself with a request like this one, and
/// nobody has to be signed in for it.
const REGISTRATIONS: Limit = Limit {
    calls: 20,
    seconds: 3_600,
};
const ALL_REGISTRATIONS: Limit = Limit {
    calls: 1_000,
    seconds: 3_600,
};
const MAX_BODY_BYTES: usize = 16 * 1024;
const MAX_REDIRECT_URIS: usize = 10;

type Handled = Result<Response, Response>;

pub(crate) fn router(game: Arc<Game>) -> Router {
    Router::new()
        // At the root, and with the path of the MCP address after it.
        .route("/.well-known/oauth-protected-resource", get(resource))
        .route(
            "/.well-known/oauth-protected-resource/{*path}",
            get(resource),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server),
        )
        .route("/mcp/oauth/register", post(register))
        .route("/mcp/oauth/token", post(token))
        .route("/mcp/oauth/revoke", post(revoke))
        .with_state(game)
}

fn answer(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body.to_string(),
    )
        .into_response()
}

fn error(code: &str, description: &str) -> Response {
    answer(
        StatusCode::BAD_REQUEST,
        &json!({"error": code, "error_description": description}),
    )
}

/// The addresses, or 404 where clients cannot ask for access.
async fn open(game: &Game) -> Result<&Endpoints, Response> {
    game.client_access()
        .await
        .map_err(|cause| unavailable(&cause))?
        .ok_or_else(|| answer(StatusCode::NOT_FOUND, &json!({"error": "not_found"})))
}

/// The body, after the request was counted for its address.
async fn admitted(
    game: &Game,
    request: Request<Body>,
) -> Result<(Option<String>, Vec<u8>), Response> {
    let address = client_address(game, request.extensions(), request.headers()).await;
    count_address(game, address.as_deref()).await?;
    let body = to_bytes(request.into_body(), MAX_BODY_BYTES)
        .await
        .map_err(|_| error("invalid_request", "The request is too large"))?;
    Ok((address, body.to_vec()))
}

fn is_of_kind(request: &Request<Body>, kind: &str) -> bool {
    request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(kind))
}

fn either(result: Handled) -> Response {
    result.unwrap_or_else(|refusal| refusal)
}

// ----- Metadata ------------------------------------------------------------

/// RFC 9728.
async fn resource(State(game): State<Arc<Game>>, request: Request<Body>) -> Response {
    either(
        async {
            admitted(&game, request).await?;
            let endpoints = open(&game).await?;
            let scopes: Vec<_> = platform_mcp::scopes(Server::Player)
                .iter()
                .map(|(scope, _)| scope)
                .collect();
            Ok(answer(
                StatusCode::OK,
                &json!({
                    "resource": endpoints.resource,
                    "resource_name": "Universus",
                    "authorization_servers": [endpoints.issuer],
                    "scopes_supported": scopes,
                    "bearer_methods_supported": ["header"],
                }),
            ))
        }
        .await,
    )
}

/// RFC 8414.
async fn authorization_server(State(game): State<Arc<Game>>, request: Request<Body>) -> Response {
    either(
        async {
            admitted(&game, request).await?;
            let endpoints = open(&game).await?;
            let scopes: Vec<_> = platform_mcp::scopes(Server::Player)
                .iter()
                .map(|(scope, _)| scope)
                .collect();
            Ok(answer(
                StatusCode::OK,
                &json!({
                    "issuer": endpoints.issuer,
                    "authorization_endpoint": endpoints.authorize,
                    "token_endpoint": endpoints.token,
                    "registration_endpoint": endpoints.register,
                    "revocation_endpoint": endpoints.revoke,
                    "scopes_supported": scopes,
                    "response_types_supported": ["code"],
                    "response_modes_supported": ["query"],
                    "grant_types_supported": ["authorization_code", "refresh_token"],
                    "token_endpoint_auth_methods_supported": ["none"],
                    "revocation_endpoint_auth_methods_supported": ["none"],
                    "code_challenge_methods_supported": ["S256"],
                    "client_id_metadata_document_supported": true,
                    "authorization_response_iss_parameter_supported": true,
                }),
            ))
        }
        .await,
    )
}

// ----- Registration --------------------------------------------------------

/// RFC 7591, for clients without a document of their own.
async fn register(State(game): State<Arc<Game>>, request: Request<Body>) -> Response {
    either(register_client(&game, request).await)
}

async fn register_client(game: &Game, request: Request<Body>) -> Handled {
    let invalid = |text: &str| error("invalid_client_metadata", text);
    let is_json = is_of_kind(&request, "application/json");
    let (address, body) = admitted(game, request).await?;
    open(game).await?;
    let body: Value = Some(&body)
        .filter(|_| is_json)
        .and_then(|body| serde_json::from_slice(body).ok())
        .ok_or_else(|| invalid("Send a JSON object"))?;
    let redirect_uris: Vec<String> = body["redirect_uris"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|uri| uri.as_str().map(str::to_string))
        .collect();
    if !(1..=MAX_REDIRECT_URIS).contains(&redirect_uris.len())
        || body["redirect_uris"].as_array().map(Vec::len) != Some(redirect_uris.len())
        || !redirect_uris.iter().all(|uri| is_redirect_uri(uri))
    {
        return Err(error(
            "invalid_redirect_uri",
            "Give 1 to 10 addresses that use https, or http on localhost",
        ));
    }
    for (field, needed) in [
        ("grant_types", "authorization_code"),
        ("response_types", "code"),
    ] {
        let given = &body[field];
        if !given.is_null()
            && !given
                .as_array()
                .is_some_and(|given| given.iter().any(|one| one == needed))
        {
            return Err(invalid("Only the authorization code flow is offered"));
        }
    }
    let name = match &body["client_name"] {
        Value::Null => host_of(&redirect_uris[0]).unwrap_or_default(),
        Value::String(name) => name.clone(),
        _ => return Err(invalid("client_name must be a text")),
    };
    let name = shown_name(&name);
    if name.is_empty() {
        return Err(invalid("client_name shows nothing"));
    }
    // Counted last, so that a mistake does not use it up.
    let who = address.as_deref().unwrap_or("unknown");
    count(game, &format!("mcp:register:{who}"), REGISTRATIONS).await?;
    count(game, "mcp:register", ALL_REGISTRATIONS).await?;
    let client = game
        .first
        .register_mcp_client(&name, &redirect_uris)
        .await
        .map_err(|error| unavailable(&error.to_string()))?;
    // Says what was made of the request: every client goes without a secret.
    Ok(answer(
        StatusCode::CREATED,
        &json!({
            "client_id": client.client_id,
            "client_name": client.name,
            "redirect_uris": client.redirect_uris,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        }),
    ))
}

// ----- Tokens --------------------------------------------------------------

async fn token(State(game): State<Arc<Game>>, request: Request<Body>) -> Response {
    either(give_token(&game, request).await)
}

/// The shard of the player that a code or token belongs to.
async fn records(game: &Game, universe_id: Option<i64>) -> Result<Option<Database>, Response> {
    let Some(universe_id) = universe_id else {
        return Ok(None);
    };
    let fail = |error| unavailable(&format!("{error:?}"));
    let Some(accounts) = game
        .accounts
        .for_universe(universe_id)
        .await
        .map_err(fail)?
    else {
        return Ok(None);
    };
    accounts
        .durable()
        .map(|found| Some(found.clone()))
        .map_err(fail)
}

async fn give_token(game: &Game, request: Request<Body>) -> Handled {
    let is_form = is_of_kind(&request, "application/x-www-form-urlencoded");
    let (_, body) = admitted(game, request).await?;
    let endpoints = open(game).await?;
    let missing = || {
        error(
            "invalid_request",
            "A parameter is missing, repeated or malformed",
        )
    };
    let form = Some(&body)
        .filter(|_| is_form)
        .and_then(|body| parameters(body))
        .ok_or_else(missing)?;
    let given = |name: &str| form.get(name).map(String::as_str);
    let grant_type = given("grant_type").ok_or_else(missing)?;
    if !matches!(grant_type, "authorization_code" | "refresh_token") {
        return Err(error("unsupported_grant_type", "This grant is not offered"));
    }
    let client_id = given("client_id").ok_or_else(missing)?;
    if !given("resource").is_some_and(|asked| endpoints.is_resource(asked)) {
        return Err(error(
            "invalid_target",
            "resource must be the address of this MCP server",
        ));
    }
    // One text for all of these, which tells nobody what was right.
    let refused = || {
        error(
            "invalid_grant",
            "The code or refresh token is not valid here",
        )
    };
    let secret = given(if grant_type == "refresh_token" {
        "refresh_token"
    } else {
        "code"
    })
    .ok_or_else(missing)?;
    let Some(records) = records(game, mcp_grant_universe(secret)).await? else {
        return Err(refused());
    };
    let granted = if grant_type == "refresh_token" {
        records
            .refresh_mcp_tokens(secret, client_id, &endpoints.resource)
            .await
    } else {
        let code_challenge =
            challenge_of(given("code_verifier").ok_or_else(missing)?).ok_or_else(missing)?;
        let proof = McpCodeProof {
            client_id: client_id.to_string(),
            redirect_uri: given("redirect_uri").map(str::to_string),
            resource: endpoints.resource.clone(),
            code_challenge,
        };
        records.exchange_mcp_code(secret, &proof).await
    };
    let McpGrantedTokens {
        access_token,
        refresh_token,
        scopes,
    } = granted
        .map_err(|error| unavailable(&error.to_string()))?
        .ok_or_else(refused)?;
    Ok(answer(
        StatusCode::OK,
        &json!({
            "access_token": access_token,
            "token_type": "Bearer",
            "expires_in": ACCESS_TOKEN_SECONDS,
            "refresh_token": refresh_token,
            "scope": scopes.join(" "),
        }),
    ))
}

/// RFC 7009. Goes on working while clients cannot ask for access.
async fn revoke(State(game): State<Arc<Game>>, request: Request<Body>) -> Response {
    either(end_connection(&game, request).await)
}

async fn end_connection(game: &Game, request: Request<Body>) -> Handled {
    let is_form = is_of_kind(&request, "application/x-www-form-urlencoded");
    let (_, body) = admitted(game, request).await?;
    let form = Some(&body)
        .filter(|_| is_form)
        .and_then(|body| parameters(body));
    let Some((token, client_id)) = form
        .as_ref()
        .and_then(|form| form.get("token").zip(form.get("client_id")))
    else {
        return Err(error("invalid_request", "token and client_id are needed"));
    };
    let universe =
        mcp_token_universe(McpServerKind::Player, token).or_else(|| mcp_grant_universe(token));
    if let Some(records) = records(game, universe).await? {
        records
            .end_mcp_connection(token, client_id)
            .await
            .map_err(|error| unavailable(&error.to_string()))?;
    }
    // Also for a token that does not exist, as the RFC says.
    Ok(answer(StatusCode::OK, &json!({})))
}
