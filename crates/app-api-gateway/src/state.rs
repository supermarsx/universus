//! In-process state behind the gateway routes, one file per store.

mod analytics;
mod marketplace;
mod players;
mod shards;
mod themes;

use std::sync::{Arc, Mutex};

use game_marketplace::MarketplaceStore;

use analytics::AnalyticsState;
use players::GameState;
use shards::ShardState;

pub use analytics::*;
pub use marketplace::*;
pub use players::*;
pub use shards::*;
pub use themes::*;

#[derive(Clone)]
pub struct AppState {
    inner: Arc<Mutex<GameState>>,
    shard_inner: Arc<Mutex<ShardState>>,
    analytics_inner: Arc<Mutex<AnalyticsState>>,
    marketplace_inner: Arc<Mutex<MarketplaceStore>>,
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
            marketplace_inner: Arc::new(Mutex::new(marketplace::seeded_store())),
        }
    }
}

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}
