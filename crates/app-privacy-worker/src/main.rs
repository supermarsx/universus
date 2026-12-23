use app_privacy_worker::{
    healthcheck_from_env, spawn_privacy_service_server, DeliveryState, ExportEncryptor,
    HealthState, OpsPublisher, PrivacyWorker, ProcessorSettings, WorkerConfig, WorkerError,
    SERVICE_NAME,
};
use platform_db::{CommunicationEvidenceKey, Shard, ShardRouter};
use platform_observability::work::{self, beat};
use std::{process::ExitCode, sync::Arc, time::Duration};
use tokio::{
    sync::watch,
    time::{timeout, Instant},
};

#[tokio::main]
async fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        return if healthcheck_from_env().is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    platform_observability::init(SERVICE_NAME);
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(
                service = SERVICE_NAME,
                error_code = error.code(),
                "privacy worker stopped with a fatal error"
            );
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), WorkerError> {
    let config = WorkerConfig::from_env()?;
    if std::env::var("DATABASE_URL").map_or(true, |url| url.trim().is_empty()) {
        return Err(WorkerError::MissingConfiguration);
    }
    let shards = ShardRouter::from_environment().map_err(|error| {
        tracing::error!(service = SERVICE_NAME, %error, "the databases are not configured");
        WorkerError::DatabaseConfiguration
    })?;
    shards.announce(SERVICE_NAME);

    if !config.run_once {
        shards.monitor().start().map_err(|error| {
            tracing::error!(%error, "the metrics port cannot be opened");
            WorkerError::HealthServer
        })?;
    }

    let encryptor = ExportEncryptor::from_keyring(
        config.export_keyring.clone(),
        config.export_max_plaintext_bytes,
    )?;
    let delivery = DeliveryState::new(
        shards.clone(),
        Arc::new(encryptor.clone()),
        config.export_delivery_token_ttl_seconds,
    )?;
    let ops = match (config.realtime_url, config.realtime_token) {
        (Some(url), Some(token)) => OpsPublisher::new(url, token)?,
        (None, None) => OpsPublisher::disabled(),
        _ => return Err(WorkerError::InvalidConfiguration),
    };
    let settings = ProcessorSettings {
        worker_id: config.worker_id.clone(),
        universe_id: config.universe_id,
        claim_limit: config.claim_limit,
        claim_timeout: config.claim_timeout,
        lease_seconds: config.lease_seconds,
        job_timeout: config.job_timeout,
        retry_delay_seconds: config.retry_delay_seconds,
        export_expires_in_seconds: config.export_expires_in_seconds,
        privacy_outbox_retention_days: config.privacy_outbox_retention_days,
    };
    settings.validate()?;

    let health = HealthState::new(config.readiness_stale_after);
    for shard in shards.shards() {
        health.of_shard(shard.shard_id());
    }
    let health_server =
        spawn_privacy_service_server(config.health_addr, Arc::clone(&health), delivery)?;
    let first_start = tokio::spawn(ready_until_first_gateway(shards.clone(), health.clone()));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = shutdown_tx.send(true);
    });

    tracing::info!(
        service = SERVICE_NAME,
        run_once = config.run_once,
        claim_limit = config.claim_limit,
        claim_timeout_seconds = config.claim_timeout.as_secs(),
        lease_seconds = config.lease_seconds,
        job_timeout_seconds = config.job_timeout.as_secs(),
        poll_interval_ms = config.poll_interval.as_millis() as u64,
        tenant_scoped = config.universe_id.is_some(),
        has_realtime_url = ops.is_enabled(),
        "privacy worker started"
    );
    ops.publish(
        "privacy.worker.started",
        &serde_json::json!({
            "claimLimit": config.claim_limit,
            "tenantScoped": config.universe_id.is_some()
        }),
    )
    .await;

    let work = Work {
        first: shards.first_shard().clone(),
        settings,
        encryptor,
        evidence_key: config.communication_evidence_key.clone(),
        ops: ops.clone(),
        health: health.clone(),
        // Every request of a cycle may take its whole time.
        stale_after: config.poll_interval
            + config.job_timeout * u32::try_from(config.claim_limit).unwrap_or(100).max(1)
            + Duration::from_secs(1_800),
        poll_interval: config.poll_interval,
        retention_interval: config.retention_interval,
    };
    let result = if config.run_once {
        let failures = shards
            .once_per_shard(|shard| {
                let work = work.clone();
                async move {
                    let worker = work
                        .worker(&shard)
                        .await
                        .map_err(|error| error.to_string())?;
                    work.cycle(&shard, &worker)
                        .await
                        .map_err(|error| error.to_string())?;
                    work.retention(&shard, &worker)
                        .await
                        .map_err(|error| error.to_string())
                }
            })
            .await;
        for (shard_id, error) in &failures {
            tracing::error!(
                service = SERVICE_NAME,
                shard_id,
                error,
                "privacy work failed"
            );
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(WorkerError::ClaimFailed)
        }
    } else {
        shards
            .run_per_shard(shutdown_rx, move |shard, stop| {
                let work = work.clone();
                async move { work.run(&shard, stop).await }
            })
            .await;
        Ok(())
    };

    first_start.abort();
    health.mark_shutdown();
    ops.publish("privacy.worker.stopped", &serde_json::json!({}))
        .await;
    health_server.shutdown().await?;
    result?;
    tracing::info!(service = SERVICE_NAME, "privacy worker shutdown complete");
    Ok(())
}

/// The gateway starts once this worker is ready, and only a gateway sets up the
/// directory that the work with several shards needs. So the worker is ready while
/// the directory is empty. From then on its shards say whether it is.
async fn ready_until_first_gateway(shards: ShardRouter, health: Arc<HealthState>) {
    loop {
        match shards.awaits_first_gateway().await {
            Ok(true) => health.mark_database_success(),
            Ok(false) => break,
            Err(_) => health.mark_not_ready(),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    health.mark_not_ready();
}

/// The work on each shard, which goes on whatever becomes of the others.
#[derive(Clone)]
struct Work {
    /// Where staff change the periods and approve the deletion.
    first: Arc<Shard>,
    settings: ProcessorSettings,
    encryptor: ExportEncryptor,
    evidence_key: CommunicationEvidenceKey,
    ops: OpsPublisher,
    health: Arc<HealthState>,
    stale_after: Duration,
    poll_interval: Duration,
    retention_interval: Duration,
}

impl Work {
    async fn worker(&self, shard: &Shard) -> Result<PrivacyWorker, WorkerError> {
        shard
            .database()
            .privacy_repository_ready()
            .await
            .map_err(|_| WorkerError::RepositoryNotReady)?;
        let worker = PrivacyWorker::new(
            shard.database().clone(),
            self.settings.clone(),
            self.encryptor.clone(),
            self.evidence_key.clone(),
            self.ops.clone(),
        )?
        .on_shard(shard.shard_id());
        if shard.shard_id() == self.first.shard_id() {
            return Ok(worker);
        }
        Ok(worker.with_settings_from(self.first.database().clone()))
    }

    async fn run(&self, shard: &Shard, mut stop: watch::Receiver<bool>) {
        let mut worker = None;
        let mut next_retention = Instant::now();
        while !*stop.borrow() {
            beat("privacy", self.stale_after);
            if worker.is_none() {
                match self.worker(shard).await {
                    Ok(ready) => worker = Some(ready),
                    Err(error) => tracing::error!(
                        service = SERVICE_NAME,
                        shard_id = shard.shard_id(),
                        error_code = error.code(),
                        "privacy work cannot begin"
                    ),
                }
            }
            if let Some(worker) = &worker {
                let _ = self.cycle(shard, worker).await;
                if Instant::now() >= next_retention {
                    let _ = self.retention(shard, worker).await;
                    next_retention = Instant::now() + self.retention_interval;
                }
            }
            let _ = timeout(self.poll_interval, stop.wait_for(|stopping| *stopping)).await;
        }
    }

    async fn cycle(&self, shard: &Shard, worker: &PrivacyWorker) -> Result<(), WorkerError> {
        let shard_id = shard.shard_id();
        let health = self.health.of_shard(shard_id);
        match work::run("privacy", worker.run_cycle()).await {
            Ok(report) => {
                if report.failure_unrecorded == 0 {
                    health.mark_database_success();
                } else {
                    health.mark_not_ready();
                }
                tracing::info!(
                    service = SERVICE_NAME,
                    shard_id,
                    claimed = report.claimed,
                    completed = report.completed,
                    failure_recorded = report.failure_recorded,
                    lease_lost = report.lease_lost,
                    failure_unrecorded = report.failure_unrecorded,
                    "privacy worker cycle completed"
                );
                let mut announced = serde_json::json!(report);
                announced["shardId"] = shard_id.into();
                self.ops
                    .publish("privacy.worker.cycle_completed", &announced)
                    .await;
                Ok(())
            }
            Err(error) => {
                health.mark_not_ready();
                shard.suspect().await;
                tracing::error!(
                    service = SERVICE_NAME,
                    shard_id,
                    error_code = error.code(),
                    "privacy worker cycle failed"
                );
                self.ops
                    .publish(
                        "privacy.worker.cycle_failed",
                        &serde_json::json!({"shardId": shard_id, "errorCode": error.code()}),
                    )
                    .await;
                Err(error)
            }
        }
    }

    async fn retention(&self, shard: &Shard, worker: &PrivacyWorker) -> Result<(), WorkerError> {
        let shard_id = shard.shard_id();
        match worker.run_retention().await {
            Ok(()) => {
                tracing::info!(
                    service = SERVICE_NAME,
                    shard_id,
                    "privacy retention completed"
                );
                Ok(())
            }
            Err(error) => {
                self.health.of_shard(shard_id).mark_not_ready();
                tracing::error!(
                    service = SERVICE_NAME,
                    shard_id,
                    error_code = error.code(),
                    "privacy retention failed"
                );
                Err(error)
            }
        }
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
