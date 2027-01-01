mod account_age;
mod achievements;
mod acs_groups;
mod admin;
mod ads;
mod alliance;
mod analytics;
mod antiabuse;
mod auth;
mod blocks;
mod bot_profile;
mod bot_shopping;
pub mod bot_society;
mod bots;
mod cached;
mod chat;
mod communication;
mod config;
mod connection;
mod cosmetics;
mod directory;
mod fleet;
mod funding_access;
mod funding_payments;
mod galaxy;
mod gameplay;
mod handover;
pub use handover::HandoverAction;
mod home_debris;
mod leaderboard;
mod leases;
mod live;
mod marketplace;
mod mcp;
mod mcp_approvals;
mod mcp_commands;
mod mcp_oauth;
mod messaging;
mod missiles;
mod monitoring;
mod moons;
mod notifications;
mod oauth;
mod paging;
mod payments;
mod planet_images;
mod policy;
mod premium;
mod privacy;
mod promotions;
mod queue_listener;
mod rbac;
mod recovery;
mod relationships;
mod reports;
mod rips;
mod scheduler_tasks;
mod shard_ops;
mod shards;
mod sitting;
pub use sitting::SittingAction;
mod staff_chat;
mod themes;
mod universes;

pub use acs_groups::*;
pub use analytics::*;
pub use auth::*;
pub use chat::*;
pub use communication::*;
pub use fleet::*;
pub use funding_payments::*;
pub use gameplay::*;
pub use home_debris::*;
pub use leases::*;
pub use live::*;
pub use missiles::*;
pub use monitoring::*;
pub use moons::*;
pub use notifications::*;
pub(crate) use paging::{newer_than, older_than};
pub use privacy::*;
pub use rips::*;
pub use scheduler_tasks::*;
pub use shard_ops::*;
pub use shards::*;
pub use universes::*;

// Nothing public in these yet beyond `Database` methods; types added later are
// exported without another edit here.
#[allow(unused_imports)]
pub use achievements::*;
#[allow(unused_imports)]
pub use admin::*;
#[allow(unused_imports)]
pub use ads::*;
#[allow(unused_imports)]
pub use alliance::*;
#[allow(unused_imports)]
pub use antiabuse::*;
#[allow(unused_imports)]
pub use blocks::*;
#[allow(unused_imports)]
pub use bots::*;
#[allow(unused_imports)]
pub use config::*;
#[allow(unused_imports)]
pub use cosmetics::*;
#[allow(unused_imports)]
pub use directory::*;
#[allow(unused_imports)]
pub use galaxy::*;
#[allow(unused_imports)]
pub use leaderboard::*;
#[allow(unused_imports)]
pub use marketplace::*;
#[allow(unused_imports)]
pub use mcp::*;
pub use mcp_approvals::*;
pub use mcp_commands::*;
pub use mcp_oauth::*;
#[allow(unused_imports)]
pub use messaging::*;
#[allow(unused_imports)]
pub use oauth::*;
#[allow(unused_imports)]
pub use payments::*;
#[allow(unused_imports)]
pub use planet_images::*;
#[allow(unused_imports)]
pub use policy::*;
#[allow(unused_imports)]
pub use premium::*;
#[allow(unused_imports)]
pub use promotions::*;
#[allow(unused_imports)]
pub use rbac::*;
#[allow(unused_imports)]
pub use recovery::*;
#[allow(unused_imports)]
pub use reports::*;
#[allow(unused_imports)]
pub use themes::*;

use deadpool_postgres::{Pool, Runtime};

#[derive(Clone)]
pub struct Database {
    pool: Pool,
    target: std::sync::Arc<platform_tls::PostgresTarget>,
}

pub type DbResult<T> = Result<T, String>;

impl Database {
    /// For a service that does much side by side. Connections are only made when
    /// they are needed.
    pub fn allow_connections(&self, connections: usize) {
        self.pool.resize(connections.max(1));
    }

    /// Call this after work was stopped in the middle, by a time limit for
    /// example. What it asked the server goes on there, and its connection is
    /// back in the pool: whoever gets that one next would wait for the answer to
    /// a question of somebody else. So the idle connections are closed, and what
    /// they are still doing is cancelled. Connections in use are left alone.
    pub async fn end_stopped_work(&self) {
        const LIMIT: std::time::Duration = std::time::Duration::from_secs(2);
        let mut unfinished = Vec::new();
        self.pool.retain(|client, _| {
            unfinished.push(client.cancel_token());
            false
        });
        let cancelling = unfinished.iter().map(|query| {
            tokio::time::timeout(LIMIT, async {
                match &self.target.tls {
                    None => query.cancel_query(tokio_postgres::NoTls).await,
                    Some(tls) => query.cancel_query(tls.clone()).await,
                }
            })
        });
        for result in futures_util::future::join_all(cancelling).await {
            // A server that does not answer has other people to report that.
            if let Ok(Err(error)) = result {
                tracing::warn!(%error, "a stopped query could not be cancelled");
            }
        }
    }

    pub fn from_env() -> Option<Self> {
        Self::try_from_env().ok().flatten()
    }

    /// Build a database pool from the runtime configuration without silently
    /// discarding malformed URLs or pool construction errors.
    pub fn try_from_env() -> DbResult<Option<Self>> {
        let Some(database_url) = std::env::var("DATABASE_URL")
            .ok()
            .filter(|value| !value.trim().is_empty())
        else {
            return Ok(None);
        };
        Self::from_database_url(&database_url).map(Some)
    }

    /// Build a database pool from an explicit URL. This is primarily useful
    /// for dependency injection and isolated integration tests; production
    /// callers should normally use [`Database::try_from_env`].
    pub fn from_database_url(database_url: &str) -> DbResult<Self> {
        let (manager, target) = connection::manager(database_url, |_| {})
            .map_err(|error| format!("invalid DATABASE_URL: {error}"))?;
        let pool = Pool::builder(manager)
            .max_size(16)
            .runtime(Runtime::Tokio1)
            .build()
            .map_err(|error| format!("unable to create database pool: {error}"))?;
        Ok(Self { pool, target })
    }

    pub async fn ping(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .simple_query("SELECT 1")
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}
