//! In-process state behind the gateway routes, one file per store.

mod analytics;
mod shards;

use std::sync::{Arc, Mutex};

use analytics::AnalyticsState;
use shards::ShardState;

pub use analytics::*;
pub use shards::*;

#[derive(Clone)]
pub struct AppState {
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
            shard_inner: Arc::new(Mutex::new(ShardState::default())),
            analytics_inner: Arc::new(Mutex::new(AnalyticsState::default())),
        }
    }
}
