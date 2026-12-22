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
mod live;
mod marketplace;
mod mcp;
mod mcp_approvals;
mod mcp_commands;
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
mod shards;
mod themes;
mod universes;
mod waits;

pub use acs_groups::*;
pub use analytics::*;
pub use auth::*;
pub use chat::*;
pub use communication::*;
pub use fleet::*;
pub use gameplay::*;
pub use live::*;
pub use missiles::*;
pub use moons::*;
pub use notifications::*;
pub use privacy::*;
pub use rips::*;
pub use scheduler_tasks::*;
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
