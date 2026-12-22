//! The routers of the game behind the tools, and the databases of the servers.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::providers::SignInProviders;
use app_api_gateway::rate_limit::RateLimits;
use app_api_gateway::routes::build_router_with_limits;
use axum::body::{Body, Bytes, HttpBody};
use axum::http::{header, Request, StatusCode};
use axum::Router;
use platform_auth::{Claims, LiveSession, TrustedProxies};
use platform_db::{Database, McpPolicyVersion, StaffActor, StaffError};
use platform_mcp::oauth::Endpoints;
use platform_mcp::Wire;
use platform_policy::{Policy, RateLimiter};
use serde_json::Value;
use tower::ServiceExt;

use crate::SERVICE_NAME;

/// Enough for the largest answer of a route.
const MAX_ANSWER_BYTES: usize = 8 * 1024 * 1024;

pub struct Game {
    pub(crate) accounts: AccountRepository,
    /// The database that the admin API works on. It also holds the policy.
    pub(crate) first: Database,
    pub(crate) limiter: RateLimiter,
    pub(crate) proxies: TrustedProxies,
    /// Behind a lock only because this router cannot be shared, just copied.
    admin: Mutex<Router>,
    /// The site's router for each shard.
    players: Mutex<HashMap<String, Router>>,
    limits: RateLimits,
    policy: Mutex<Option<(i64, Policy)>>,
    endpoints: Option<Endpoints>,
}

/// On whose behalf a route is called.
#[derive(Clone)]
pub(crate) enum Person {
    Player {
        accounts: AccountRepository,
        claims: Box<Claims>,
        session: Box<LiveSession>,
    },
    Staff(StaffActor),
}

pub(crate) struct Answer {
    pub status: StatusCode,
    pub body: Value,
}

impl Game {
    pub fn new(
        first: Database,
        accounts: AccountRepository,
        limiter: RateLimiter,
        proxies: TrustedProxies,
    ) -> Self {
        Self {
            admin: Mutex::new(app_admin_api::build_router(
                app_admin_api::state::AppState::new(first.clone()).with_limiter(limiter.clone()),
            )),
            limits: RateLimits::new(limiter.clone()),
            players: Mutex::default(),
            policy: Mutex::default(),
            endpoints: None,
            accounts,
            first,
            limiter,
            proxies,
        }
    }

    /// Lets clients ask players for access, under these public addresses.
    pub fn with_client_access(mut self, endpoints: Option<Endpoints>) -> Self {
        self.endpoints = endpoints;
        self
    }

    /// The addresses for clients that ask for access. `None` where the operator
    /// has not set them, or the policy has switched this off.
    pub(crate) async fn client_access(&self) -> Result<Option<&Endpoints>, String> {
        let Some(endpoints) = &self.endpoints else {
            return Ok(None);
        };
        let (_, policy) = self.policy().await?;
        Ok((policy.servers.player && policy.servers.oauth).then_some(endpoints))
    }

    /// The policy in force, read anew every time, so that a change counts from
    /// the next call on. An error means that nothing is allowed.
    pub(crate) async fn policy(&self) -> Result<(i64, Policy), String> {
        let McpPolicyVersion {
            version, document, ..
        } = self
            .first
            .mcp_policy()
            .await
            .map_err(|error| error.to_string())?
            .ok_or("there is no policy")?;
        let mut known = self.policy.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, policy)) = known.as_ref().filter(|(known, _)| *known == version) {
            return Ok((version, policy.clone()));
        }
        let policy = Policy::read(&document)
            .map_err(|error| format!("version {version} of the policy is not usable: {error}"))?;
        *known = Some((version, policy.clone()));
        Ok((version, policy))
    }

    fn player_router(&self, accounts: &AccountRepository) -> Result<Router, String> {
        let shard = accounts
            .shard()
            .ok_or("the shard of the account is not known")?;
        let mut routers = self.players.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(routers
            .entry(shard.shard_id().to_string())
            .or_insert_with(|| {
                build_router_with_limits(
                    SERVICE_NAME,
                    Some(shard.database().clone()),
                    accounts.clone(),
                    SignInProviders::none(),
                    self.limits.clone(),
                )
            })
            .clone())
    }

    /// Sends a request to a route. The person goes along as extensions, which
    /// nothing but this process can set.
    pub(crate) async fn send(&self, person: &Person, wire: &Wire) -> Result<Answer, String> {
        let mut request = Request::builder()
            .method(wire.method)
            .uri(&wire.target)
            .header(header::CONTENT_TYPE, "application/json")
            .body(match &wire.body {
                Some(body) => Body::from(body.to_string()),
                None => Body::empty(),
            })
            .map_err(|error| error.to_string())?;
        let router = match person {
            Person::Player {
                accounts,
                claims,
                session,
            } => {
                request.extensions_mut().insert((**claims).clone());
                request.extensions_mut().insert((**session).clone());
                self.player_router(accounts)?
            }
            Person::Staff(actor) => {
                request.extensions_mut().insert(actor.clone());
                self.admin
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            }
        };
        let response = match router.oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        let status = response.status();
        let is_json = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|kind| kind.to_str().ok())
            .is_some_and(|kind| kind.starts_with("application/json"));
        let bytes = read(response.into_body()).await?;
        let body = if is_json {
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?
        } else {
            Value::Null
        };
        Ok(Answer { status, body })
    }

    pub(crate) async fn ready(&self) -> Result<(), StaffError> {
        self.first.mcp_policy().await.map(drop)
    }
}

async fn read(mut body: axum::body::BoxBody) -> Result<Bytes, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = body.data().await {
        let chunk = chunk.map_err(|error| error.to_string())?;
        if bytes.len() + chunk.len() > MAX_ANSWER_BYTES {
            return Err("the answer is too large".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes.into())
}
