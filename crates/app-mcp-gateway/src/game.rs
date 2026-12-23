//! The routers of the game behind the tools, and the databases of the servers.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use app_admin_api::routing::HomeShard;
use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::providers::SignInProviders;
use app_api_gateway::rate_limit::RateLimits;
use app_api_gateway::routes::build_router_with_limits;
use axum::body::{Body, Bytes, HttpBody};
use axum::http::{header, Request, StatusCode};
use axum::Router;
use platform_auth::{Claims, LiveSession, TrustedProxies};
use platform_db::{Database, McpPolicyVersion, ShardRouter, StaffActor};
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
    pub(crate) shards: ShardRouter,
    /// The first shard. Clients are registered there.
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
    Staff {
        actor: StaffActor,
        /// Where the account and the token are.
        home: HomeShard,
    },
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
        let shards = accounts
            .several_shards()
            .cloned()
            .unwrap_or_else(|| first.clone().into());
        Self {
            admin: Mutex::new(app_admin_api::build_router(
                app_admin_api::state::AppState::sharded(shards.clone())
                    .with_limiter(limiter.clone()),
            )),
            shards,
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
        } = self.latest_policy().await?;
        let mut known = self.policy.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, policy)) = known.as_ref().filter(|(known, _)| *known == version) {
            return Ok((version, policy.clone()));
        }
        let policy = Policy::read(&document)
            .map_err(|error| format!("version {version} of the policy is not usable: {error}"))?;
        *known = Some((version, policy.clone()));
        Ok((version, policy))
    }

    /// The first shard has the original, and the others a copy, which counts
    /// while the first one is stopped.
    async fn latest_policy(&self) -> Result<McpPolicyVersion, String> {
        let mut problem = "there is no policy".to_string();
        for shard in self.shards.shards() {
            if self.shards.only_shard().is_none() && self.shards.usable(shard).await.is_err() {
                continue;
            }
            match shard.database().mcp_policy().await {
                Ok(Some(policy)) => return Ok(policy),
                Ok(None) => {}
                Err(error) => {
                    problem = error.to_string();
                    shard.suspect().await;
                }
            }
        }
        Err(problem)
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
        if matches!(person, Person::Staff { .. }) && wire.method != "GET" {
            return Err("a change of the staff goes to a named shard".to_string());
        }
        let first = self.ask(person, wire, None).await?;
        let others = match person {
            Person::Staff { .. } if first.status == StatusCode::NOT_FOUND => {
                &self.shards.shards()[1..]
            }
            _ => &[],
        };
        // The tools name no shard. What the first one does not know may be on
        // another: numbers are given out once.
        for shard in others {
            let answer = self.ask(person, wire, Some(shard.shard_id())).await?;
            if answer.status == StatusCode::OK {
                return Ok(answer);
            }
        }
        Ok(first)
    }

    /// The same for a change of the staff, on the shard that it belongs to.
    pub(crate) async fn send_to(
        &self,
        shard_id: &str,
        person: &Person,
        wire: &Wire,
    ) -> Result<Answer, String> {
        self.ask(person, wire, Some(shard_id)).await
    }

    async fn ask(
        &self,
        person: &Person,
        wire: &Wire,
        shard_id: Option<&str>,
    ) -> Result<Answer, String> {
        let mut request = Request::builder()
            .method(wire.method)
            .uri(&wire.target)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(shard_id) = shard_id {
            request = request.header(app_admin_api::routing::SHARD_HEADER, shard_id);
        }
        let mut request = request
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
            Person::Staff { actor, home } => {
                request.extensions_mut().insert(actor.clone());
                request.extensions_mut().insert(home.clone());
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

    pub(crate) async fn ready(&self) -> Result<(), String> {
        self.latest_policy().await.map(drop)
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
