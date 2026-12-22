//! In-process state behind the gateway routes, one file per store.

mod analytics;
mod config;
mod galaxy;
mod marketplace;
mod players;
mod shards;
mod themes;
mod universes;

use std::sync::{Arc, Mutex};

use game_galaxy::GalaxyStore;
use game_marketplace::MarketplaceStore;
use game_universe::UniverseManager;
use platform_config::ConfigStore;

use analytics::AnalyticsState;
use players::GameState;
use shards::ShardState;

pub use analytics::*;
pub use config::*;
pub use galaxy::*;
pub use marketplace::*;
pub use players::*;
pub use shards::*;
pub use themes::*;
pub use universes::*;

#[derive(Clone)]
pub struct AppState {
    inner: Arc<Mutex<GameState>>,
    shard_inner: Arc<Mutex<ShardState>>,
    analytics_inner: Arc<Mutex<AnalyticsState>>,
    universe_inner: Arc<Mutex<UniverseManager>>,
    marketplace_inner: Arc<Mutex<MarketplaceStore>>,
    config_inner: Arc<Mutex<ConfigStore>>,
    galaxy_inner: Arc<Mutex<GalaxyStore>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(GameState::default())),
            shard_inner: Arc::new(Mutex::new(ShardState::default())),
            analytics_inner: Arc::new(Mutex::new(AnalyticsState::default())),
            universe_inner: Arc::new(Mutex::new(universes::seeded_manager())),
            marketplace_inner: Arc::new(Mutex::new(marketplace::seeded_store())),
            config_inner: Arc::new(Mutex::new(ConfigStore::with_defaults())),
            galaxy_inner: Arc::new(Mutex::new(galaxy::seeded_store())),
        }
    }
}

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn iso_now() -> String {
    // Simple ISO 8601 timestamp using unix epoch seconds
    let ts = unix_timestamp();
    let secs = ts % 60;
    let mins = (ts / 60) % 60;
    let hours = (ts / 3600) % 24;
    format!("2026-01-01T{:02}:{:02}:{:02}Z", hours, mins, secs)
}
