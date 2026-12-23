//! In-process state of the other shards. The stores are keyed by account and
//! planet numbers, which every shard counts for itself.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::analytics::AnalyticsState;
use super::AppState;

/// By name of the shard.
pub type OtherShards = HashMap<String, AppState>;

#[derive(Default)]
pub(super) struct ShardState {
    others: OtherShards,
}

impl AppState {
    /// The state of a shard other than the first, which has this one.
    pub fn for_shard(&self, shard_id: &str) -> AppState {
        self.shard_inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .others
            .entry(shard_id.to_string())
            .or_insert_with(|| AppState {
                analytics_inner: Arc::new(Mutex::new(AnalyticsState::of_shard(shard_id))),
                ..AppState::new()
            })
            .clone()
    }
}
