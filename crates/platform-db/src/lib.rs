mod achievements;
mod acs_groups;
mod admin;
mod ads;
mod alliance;
mod analytics;
mod antiabuse;
mod auth;
mod blocks;
mod bots;
mod chat;
mod communication;
mod config;
mod cosmetics;
mod directory;
mod fleet;
mod galaxy;
mod gameplay;
mod leaderboard;
mod leases;
mod live;
mod marketplace;
mod mcp;
mod mcp_oauth;
mod messaging;
mod missiles;
mod moons;
mod notifications;
mod oauth;
mod payments;
mod planet_images;
mod policy;
mod premium;
mod privacy;
mod promotions;
mod rbac;
mod reports;
mod rips;
mod scheduler_tasks;
mod schema;
mod shard_ops;
mod shards;
mod themes;
mod universes;

pub use acs_groups::*;
pub use analytics::*;
pub use auth::*;
pub use chat::*;
pub use communication::*;
pub use fleet::*;
pub use gameplay::*;
pub use leases::*;
pub use live::*;
pub use missiles::*;
pub use moons::*;
pub use notifications::*;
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
pub use reports::*;
#[allow(unused_imports)]
pub use schema::*;
#[allow(unused_imports)]
pub use themes::*;

use deadpool_postgres::{ManagerConfig, Pool, RecyclingMethod, Runtime};
use tokio_postgres::NoTls;

#[derive(Clone)]
pub struct Database {
    pool: Pool,
}

pub type DbResult<T> = Result<T, String>;

impl Database {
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
        let cancelling = unfinished
            .iter()
            .map(|query| tokio::time::timeout(LIMIT, query.cancel_query(NoTls)));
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
        let config = database_url
            .parse::<tokio_postgres::Config>()
            .map_err(|error| format!("invalid DATABASE_URL: {error}"))?;
        let mgr_config = ManagerConfig {
            recycling_method: RecyclingMethod::Fast,
        };
        let manager = deadpool_postgres::Manager::from_config(config, NoTls, mgr_config);
        let pool = Pool::builder(manager)
            .max_size(16)
            .runtime(Runtime::Tokio1)
            .build()
            .map_err(|error| format!("unable to create database pool: {error}"))?;
        Ok(Self { pool })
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
