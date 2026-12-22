//! In-process state behind the gateway routes, one file per store.

mod analytics;
mod players;
mod shards;
mod themes;

use std::sync::{Arc, Mutex};

use analytics::AnalyticsState;
use players::GameState;
use shards::ShardState;

pub use analytics::*;
pub use players::*;
pub use shards::*;
pub use themes::*;

#[derive(Clone)]
pub struct AppState {
    inner: Arc<Mutex<GameState>>,
    shard_inner: Arc<Mutex<ShardState>>,
    analytics_inner: Arc<Mutex<AnalyticsState>>,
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
        }
    }
}

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}
