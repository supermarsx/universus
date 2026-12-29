use std::net::SocketAddr;
use std::sync::OnceLock;

use axum::extract::{ConnectInfo, FromRequestParts, MatchedPath};
use axum::http::{header::AUTHORIZATION, request::Parts, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{Json, RequestExt, Router};

use platform_auth::{
    AuthConfig, Claims, LiveSession, SessionLookup, SessionRejection, SessionRequirement,
    TrustedProxies, FORWARDED_FOR_HEADER,
};

use crate::accounts::{AccountRepository, SESSION_LOOKUP_TIMEOUT};
use crate::response::{unauthorized, Rejection};
use crate::routes::staff_view::{is_view, view_refusal};

/// What a restricted account can still reach: its privacy requests, its session,
/// password, address and second factor, and the look of its pages.
const RESTRICTED_ACCOUNT_PREFIXES: &[&str] = &[
    "/api/privacy/",
    "/api/support/cases",
    "/api/auth/",
    // Colours and contrast, for the pages that are left.
    "/api/themes/current",
];

/// Whether a route stays open to somebody who has not verified their address or
/// accepted the terms: to do that, to leave, and to use their privacy rights.
fn unconditional(parts: &Parts) -> bool {
    parts.extensions.get::<MatchedPath>().is_some_and(|path| {
        RESTRICTED_ACCOUNT_PREFIXES
            .iter()
            .any(|prefix| path.as_str().starts_with(prefix))
    })
}

/// A linked player is a game character, not another identity. Match the
/// router's canonical path so encoded path parameters cannot change policy.
fn seasonal_route(method: &axum::http::Method, path: &str) -> bool {
    use axum::http::Method;
    if path.starts_with("/api/auth/") {
        return (method == Method::GET
            && matches!(
                path,
                "/api/auth/me" | "/api/auth/session" | "/api/auth/conditions"
            ))
            || (method == Method::POST && path == "/api/auth/logout");
    }
    if path.starts_with("/api/funding") {
        return method == Method::GET;
    }
    if path.starts_with("/api/payments/") || path.starts_with("/api/privacy/") {
        return method == Method::GET
            && matches!(
                path,
                "/api/payments/offer"
                    | "/api/privacy/advertising"
                    | "/api/privacy/consents"
                    | "/api/privacy/communications"
            );
    }
    !path.starts_with("/api/support/")
        && !path.starts_with("/api/mcp/")
        && !path.starts_with("/api/account/phone")
        && path != "/api/account/household"
}

/// Cached auth configuration loaded once from environment.
fn auth_config() -> AuthConfig {
    AuthConfig::from_env()
}

/// Extractor that validates a Bearer JWT and provides the user id (`sub` claim).
///
/// Handlers destructure this as `BearerToken(user_id): BearerToken` and use
/// the inner `String` as a player key.  The validated [`Claims`] are inserted
/// into request extensions so that [`AuthUser`] can retrieve them downstream,
/// and so is the [`LiveSession`] of a person's token. The [`AccountRepository`]
/// there becomes that of the shard the token is for, so whatever serves the
/// request works where the session was checked.
pub struct BearerToken(pub String);

#[axum::async_trait]
impl<S> FromRequestParts<S> for BearerToken
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if let Some(claims) = parts.extensions.get::<Claims>() {
            return Ok(Self(claims.sub.clone()));
        }

        let (claims, session, accounts) = authenticate(parts).await.map_err(|rejection| {
            if let SessionRejection::Unavailable(error) = &rejection {
                tracing::error!(%error, "live authentication session validation failed");
            }
            session_rejection_response(&rejection)
        })?;
        if is_view(&claims) {
            let path = parts.extensions.get::<MatchedPath>();
            if let Some(refused) = view_refusal(&parts.method, path) {
                return Err(refused);
            }
        }
        if let Some(mut session) = session {
            // Entering a season carries the original proof only for its pass
            // and prizes. It is never a new proof of the character's identity.
            if session.seasonal
                && !parts.extensions.get::<MatchedPath>().is_some_and(|path| {
                    matches!(
                        path.as_str(),
                        "/api/season-pass"
                            | "/api/lobby/join"
                            | "/api/achievements/prizes/prepare"
                            | "/api/achievements/prizes/transfer"
                    )
                })
            {
                session.proof_age_seconds = None;
            }
            if session.seasonal
                && !parts
                    .extensions
                    .get::<MatchedPath>()
                    .is_some_and(|path| seasonal_route(&parts.method, path.as_str()))
            {
                return Err(refusal(
                    StatusCode::FORBIDDEN,
                    "account_restricted",
                    "Use your primary account to manage your identity.",
                ));
            }
            if !unconditional(parts) {
                crate::terms::require_conditions(&session).map_err(IntoResponse::into_response)?;
            }
            parts.extensions.insert(session);
        }
        let user_id = claims.sub.clone();
        parts.extensions.insert(accounts);
        parts.extensions.insert(claims);
        Ok(Self(user_id))
    }
}

/// Axum middleware that rejects requests without a valid Bearer JWT.
///
/// Used via `route_layer(middleware::from_fn(require_bearer_auth))`.
pub async fn require_bearer_auth(
    mut request: axum::http::Request<axum::body::Body>,
    next: Next<axum::body::Body>,
) -> Response {
    if let Err(rejection) = request.extract_parts::<BearerToken>().await {
        return rejection;
    }

    next.run(request).await
}

/// Only issued for a configured, directly connected shared-site proxy.
#[derive(Clone, Copy)]
pub(crate) struct SharedStaffSite;

/// Makes `ConnectInfo` name the real client: the address a configured proxy
/// reports, or the peer itself if it is no such proxy. Wraps the whole app, so
/// limits, sessions and privacy evidence all see the same address.
pub fn with_client_address(app: Router, proxies: TrustedProxies) -> Router {
    app.layer(middleware::from_fn(
        move |mut request: Request<axum::body::Body>, next: Next<axum::body::Body>| {
            let proxies = proxies.clone();
            async move {
                let peer = request
                    .extensions()
                    .get::<ConnectInfo<SocketAddr>>()
                    .map(|ConnectInfo(address)| *address);
                // Verify the actual peer before forwarded addresses replace it.
                // The marker selects one of two configured sites, never a URL.
                if request
                    .headers()
                    .contains_key(platform_auth::SHARED_STAFF_HEADER)
                {
                    let Some(peer) = peer else {
                        return unauthorized("Unauthorized");
                    };
                    let mode = request
                        .headers()
                        .get_all(platform_auth::SHARED_STAFF_HEADER);
                    if mode.iter().count() != 1
                        || request.headers()[platform_auth::SHARED_STAFF_HEADER] != "1"
                        || std::env::var("ADMIN_SITE_SHARED_PORT").as_deref() != Ok("true")
                        || !proxies.trusts(peer.ip().to_canonical()).await
                    {
                        return unauthorized("Unauthorized");
                    }
                    request.extensions_mut().insert(SharedStaffSite);
                }
                if let Some(peer) = peer {
                    let forwarded: Vec<String> = request
                        .headers()
                        .get_all(FORWARDED_FOR_HEADER)
                        .iter()
                        .map(|value| value.to_str().unwrap_or_default().to_string())
                        .collect();
                    let client = proxies
                        .client_address(peer.ip(), forwarded.iter().map(String::as_str))
                        .await;
                    request
                        .extensions_mut()
                        .insert(ConnectInfo(SocketAddr::new(client, peer.port())));
                }
                next.run(request).await
            }
        },
    ))
}

/// Refuses unless the person confirmed their password, and their second factor
/// if they have one, in the last ten minutes.
pub fn require_recent_proof(session: Option<&LiveSession>) -> Result<(), Rejection> {
    session
        .ok_or(SessionRejection::StepUpRequired)
        .and_then(|session| session.satisfies(&SessionRequirement::RECENT_PROOF))
        .map_err(|rejection| session_rejection_response(&rejection).into())
}

/// For changes that ask for the password themselves (IDN-022): whoever has a
/// second factor gives that as well. The password alone would let a stolen one
/// change the address, or remove the account, that the factor protects.
///
/// `POST /api/auth/step-up` takes a code or a recovery code; somebody without a
/// password confirms at their provider.
pub fn require_second_factor(session: Option<&LiveSession>) -> Result<(), Rejection> {
    match session {
        Some(session) if !session.second_factor_enrolled => Ok(()),
        session => require_recent_proof(session),
    }
}

pub fn session_rejection_response(rejection: &SessionRejection) -> Response {
    if let SessionRejection::Unavailable(cause) = rejection {
        if let Some(moving) = universe_is_moving(cause) {
            return moving;
        }
    }
    refusal(
        StatusCode::from_u16(rejection.status()).unwrap_or(StatusCode::UNAUTHORIZED),
        rejection.code(),
        rejection.message(),
    )
}

/// For somebody whose universe is on its way to another shard: the same answer
/// as in any other maintenance.
pub(crate) fn universe_is_moving(cause: &str) -> Option<Response> {
    cause.contains(platform_db::UNIVERSE_MOVING).then(|| {
        refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "universe_maintenance",
            "The universe is in maintenance",
        )
    })
}

/// A refusal with a code that pages can act on.
pub fn refusal(status: StatusCode, code: &'static str, message: &str) -> Response {
    let mut response = (
        status,
        Json(serde_json::json!({
            "success": false,
            "code": code,
            "error": message,
        })),
    )
        .into_response();
    response.extensions_mut().insert(RefusalCode(code));
    response
}

/// The code of a [`refusal`], for the record of refused staff requests.
#[derive(Clone, Copy)]
pub(crate) struct RefusalCode(pub(crate) &'static str);

// ---------------------------------------------------------------------------
// AuthUser extractor — pulls validated claims from extensions
// ---------------------------------------------------------------------------

/// Extractor that provides the authenticated user's claims.
///
/// This must be used *after* [`BearerToken`] or [`require_bearer_auth`] has
/// run, because those are responsible for inserting [`Claims`] into extensions.
pub struct AuthUser(pub platform_auth::AuthUser);

/// Complete validated claims for handlers that need session metadata. The
/// claims have already passed signature, purpose, and live-session checks.
pub struct AuthenticatedClaims(pub Claims);

#[axum::async_trait]
impl<S> FromRequestParts<S> for AuthenticatedClaims
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Claims>()
            .cloned()
            .map(Self)
            .ok_or_else(|| unauthorized("Unauthorized"))
    }
}

#[axum::async_trait]
impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let claims = parts
            .extensions
            .get::<Claims>()
            .ok_or_else(|| unauthorized("Unauthorized"))?;

        Ok(AuthUser(platform_auth::AuthUser::from(claims)))
    }
}

// ---------------------------------------------------------------------------
// Role guard helper
// ---------------------------------------------------------------------------

/// Returns a 401 response if the authenticated user does not hold at least
/// the given role.
///
/// ```ignore
/// let user: AuthUser = /* extracted */;
/// if let Err(rejection) = require_role(&user.0, platform_auth::UserRole::Admin) {
///     return rejection.into_response();
/// }
/// ```
pub fn require_role(
    user: &platform_auth::AuthUser,
    minimum: platform_auth::UserRole,
) -> Result<(), Rejection> {
    platform_auth::require_role(user, minimum).map_err(|e| unauthorized(&e.to_string()).into())
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Looks a session up on the shard of the universe in the signed token, and
/// remembers that shard.
struct ShardSessions<'a> {
    accounts: &'a AccountRepository,
    found: OnceLock<AccountRepository>,
}

impl SessionLookup for ShardSessions<'_> {
    async fn live_session(
        &self,
        token: &str,
        claims: &Claims,
    ) -> Result<Option<LiveSession>, String> {
        let Some(accounts) = shard_accounts(self.accounts, claims).await? else {
            return Ok(None);
        };
        // A staff view is in no session table. `from_request_parts` limits what
        // its token can do.
        if is_view(claims) {
            let view = accounts
                .durable()
                .map_err(|error| format!("{error:?}"))?
                .live_staff_view(
                    &claims.sub,
                    claims.universe_id,
                    claims.sid.as_deref().unwrap_or_default(),
                    accounts.several_shards(),
                )
                .await
                .map_err(|error| error.to_string())?;
            let _ = self.found.set(accounts);
            return Ok(view.map(|(_, session)| session));
        }
        let session = match accounts.shard() {
            Some(shard) if accounts.several_shards().is_some() => {
                let answer = tokio::time::timeout(
                    SESSION_LOOKUP_TIMEOUT,
                    accounts.live_session(token, claims),
                )
                .await
                .unwrap_or_else(|_| Err("the shard did not answer in time".to_string()));
                if answer.is_err() {
                    shard.suspect().await;
                }
                answer?
            }
            _ => accounts.live_session(token, claims).await?,
        };
        let _ = self.found.set(accounts);
        Ok(session)
    }

    fn accepts_sessionless_tokens(&self) -> bool {
        self.accounts.accepts_sessionless_tokens()
    }
}

/// `None` if the token is for no universe there is. With one shard there is
/// nothing to choose.
pub(crate) async fn shard_accounts(
    accounts: &AccountRepository,
    claims: &Claims,
) -> Result<Option<AccountRepository>, String> {
    if accounts.several_shards().is_none() {
        return Ok(Some(accounts.clone()));
    }
    match claims.universe_id {
        Some(universe_id) => accounts
            .for_universe(universe_id)
            .await
            .map_err(|error| format!("{error:?}")),
        None => Ok(None),
    }
}

async fn authenticate(
    parts: &Parts,
) -> Result<(Claims, Option<LiveSession>, AccountRepository), SessionRejection> {
    let token = parts
        .headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(platform_auth::extract_bearer_token)
        .ok_or(SessionRejection::Unauthenticated)?;
    let accounts = parts
        .extensions
        .get::<AccountRepository>()
        .ok_or_else(|| SessionRejection::Unavailable("no account repository".to_string()))?;
    let requirement = SessionRequirement {
        allow_restricted: unconditional(parts),
        ..SessionRequirement::default()
    };
    let sessions = ShardSessions {
        accounts,
        found: OnceLock::new(),
    };
    let accepted =
        platform_auth::authenticate_session(&auth_config(), &sessions, token, requirement).await?;
    let found = match sessions.found.into_inner() {
        Some(found) => found,
        // A service has no session. Its token may name a universe; if not, it
        // only reaches routes that belong to no shard.
        None => match shard_accounts(accounts, &accepted.claims).await {
            Ok(Some(found)) => found,
            Ok(None) if accepted.claims.universe_id.is_none() => accounts.clone(),
            Ok(None) => return Err(SessionRejection::Unauthenticated),
            Err(error) => return Err(SessionRejection::Unavailable(error)),
        },
    };
    Ok((accepted.claims, accepted.session, found))
}

#[cfg(test)]
mod seasonal_tests {
    use super::seasonal_route;
    use axum::http::Method;

    #[test]
    fn linked_characters_play_but_have_no_separate_identity() {
        for path in [
            "/api/auth/email/change",
            "/api/auth/password/change",
            "/api/auth/step-up",
            "/api/auth/second-factor/enrolment",
            "/api/auth/passkeys/register/options",
            "/api/auth/oauth/link",
            "/api/auth/terms",
            "/api/account/phone",
            "/api/account/household",
            "/api/privacy/requests",
            "/api/mcp/oauth/approve",
            "/api/mcp/tokens",
            "/api/payments/orders",
        ] {
            assert!(!seasonal_route(&Method::POST, path), "{path}");
        }
        for path in [
            "/api/auth/session",
            "/api/auth/me",
            "/api/season-pass",
            "/api/achievements/worlds",
            "/api/achievements/prizes",
            "/api/planets",
        ] {
            assert!(seasonal_route(&Method::GET, path), "{path}");
        }
        for path in [
            "/api/auth/logout",
            "/api/achievements/prizes/transfer",
            "/api/shipyard/build",
        ] {
            assert!(seasonal_route(&Method::POST, path), "{path}");
        }
    }
}
