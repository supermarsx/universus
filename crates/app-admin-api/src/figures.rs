//! The state of every shard, for Prometheus and for the admin overview: both get
//! the same figures from the same function (ADM-018).

use std::time::Duration;

use futures_util::future::join_all;
use platform_db::{Database, OperationFigures};
use platform_observability::Figure;
use serde_json::{json, Value};

/// Prometheus waits ten seconds.
const LIMIT: Duration = Duration::from_secs(6);

/// A database that holds players, and its name.
pub type NamedShard = (String, Database);

/// Without a shard that does not answer, the figures of the others are there all
/// the same.
async fn read(shards: &[NamedShard]) -> Vec<(&str, Option<OperationFigures>)> {
    join_all(shards.iter().map(|(name, database)| async move {
        let read = tokio::time::timeout(LIMIT, database.operation_figures()).await;
        let figures = match read.unwrap_or_else(|_| Err("no answer in time".to_string())) {
            Ok(figures) => Some(figures),
            Err(error) => {
                tracing::error!(shard_id = %name, %error, "the figures of a shard cannot be read");
                None
            }
        };
        (name.as_str(), figures)
    }))
    .await
}

pub async fn for_prometheus(shards: &[NamedShard]) -> Vec<Figure> {
    let mut all = Vec::new();
    for (name, figures) in read(shards).await {
        all.push(Figure {
            name: "universus_shard_up",
            help: "Whether the database of the shard answers",
            labels: vec![("shard", name.to_string())],
            value: f64::from(u8::from(figures.is_some())),
        });
        all.extend(figures.iter().flat_map(|figures| figures.figures(name)));
    }
    all
}

/// One entry per shard. `answers` is false if nothing else is known.
pub async fn for_staff(shards: &[NamedShard]) -> Vec<Value> {
    read(shards)
        .await
        .into_iter()
        .map(|(name, figures)| {
            let mut entry = figures
                .as_ref()
                .map_or_else(|| json!({}), OperationFigures::to_json);
            entry["shardId"] = json!(name);
            entry["answers"] = json!(figures.is_some());
            entry
        })
        .collect()
}
