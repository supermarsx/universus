//! One task per shard, so that a shard that is stopped, slow or broken holds up
//! nobody but itself (SHD-012).

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinSet;
use tracing::Instrument;

use super::{Shard, ShardRouter};

/// Before asking again for a shard that cannot be used, and before starting
/// work again that ended in a panic.
const PAUSE: Duration = Duration::from_secs(1);

const ANNOUNCE_PAUSE: Duration = Duration::from_secs(30);

impl ShardRouter {
    /// Runs `work` for every shard until it returns, or until `stop` is true.
    /// Work begins once its shard can be used. `stop` also goes to the work,
    /// which has to watch it.
    pub async fn run_per_shard<F, Work>(&self, stop: watch::Receiver<bool>, work: F)
    where
        F: Fn(Arc<Shard>, watch::Receiver<bool>) -> Work + Clone + Send + Sync + 'static,
        Work: Future<Output = ()> + Send + 'static,
    {
        let mut shards = JoinSet::new();
        for shard in self.shards() {
            let span = tracing::info_span!("shard", shard_id = %shard.shard_id());
            shards.spawn(
                serve(self.clone(), shard.clone(), stop.clone(), work.clone()).instrument(span),
            );
        }
        while shards.join_next().await.is_some() {}
    }

    /// Runs `work` once for every shard at the same time, and returns what went
    /// wrong, by shard. The other shards are done all the same.
    pub async fn once_per_shard<F, Work>(&self, work: F) -> Vec<(String, String)>
    where
        F: Fn(Arc<Shard>) -> Work,
        Work: Future<Output = Result<(), String>> + Send + 'static,
    {
        let mut shards = JoinSet::new();
        for shard in self.shards() {
            let (router, shard) = (self.clone(), shard.clone());
            let name = shard.shard_id().to_string();
            let work = work(shard.clone());
            shards.spawn(async move {
                let result = async {
                    router
                        .usable(&shard)
                        .await
                        .map_err(|error| error.to_string())?;
                    tokio::spawn(work)
                        .await
                        .map_err(|error| error.to_string())?
                }
                .await;
                (name, result)
            });
        }
        let mut failures = Vec::new();
        while let Some(Ok((name, result))) = shards.join_next().await {
            if let Err(error) = result {
                failures.push((name, error));
            }
        }
        failures.sort();
        failures
    }
}

impl ShardRouter {
    /// What a service with these databases depends on. With several shards the
    /// work goes on when one of them stops, so only the directory is needed; the
    /// state of the shards is told by the admin API.
    pub fn monitor(&self) -> platform_observability::Monitor {
        match self.only_shard() {
            Some(shard) => shard.database().monitor(),
            None => self.directory().monitor(),
        }
    }

    /// Tells every shard, for as long as the process runs, that this copy of a
    /// service works there. Staff see it with the shards (SHD-015).
    pub fn announce(&self, service: &'static str) {
        let instance = crate::process_instance(service);
        for shard in self.shards() {
            let (shard, instance) = (shard.clone(), instance.clone());
            tokio::spawn(async move {
                loop {
                    if !shard.is_down() {
                        if let Err(error) = shard.database().worker_seen(service, &instance).await {
                            tracing::debug!(shard_id = %shard.shard_id(), %error, "not announced");
                        }
                    }
                    tokio::time::sleep(ANNOUNCE_PAUSE).await;
                }
            });
        }
    }
}

async fn serve<F, Work>(
    router: ShardRouter,
    shard: Arc<Shard>,
    mut stop: watch::Receiver<bool>,
    work: F,
) where
    F: Fn(Arc<Shard>, watch::Receiver<bool>) -> Work,
    Work: Future<Output = ()> + Send + 'static,
{
    let mut reported = false;
    while !*stop.borrow() {
        match router.usable(&shard).await {
            Ok(()) => {
                if reported {
                    tracing::info!("the shard is back");
                    reported = false;
                }
                let several = router.only_shard().is_none();
                let running = tokio::spawn(
                    platform_observability::work::on_shard(
                        several.then(|| shard.shard_id().to_string()),
                        work(shard.clone(), stop.clone()),
                    )
                    .instrument(tracing::Span::current()),
                );
                match running.await {
                    Ok(()) => return,
                    Err(error) => tracing::error!(%error, "the work for this shard starts again"),
                }
            }
            Err(error) if !reported => {
                tracing::warn!(%error, "waiting for the shard");
                reported = true;
            }
            Err(_) => {}
        }
        // An error means that nobody can say stop any more.
        let _ = tokio::time::timeout(PAUSE, stop.wait_for(|stopping| *stopping)).await;
    }
}
