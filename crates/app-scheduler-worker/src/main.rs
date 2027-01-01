mod jobs;
mod shards;

use jobs::{active_jobs, process_task, JobContext, JOBS};
use platform_consensus::LeaseCoordinator;
use platform_db::{process_instance, Database, ScheduledTaskRow, Shard, ShardRouter};
use platform_observability::{finish_within, is_stopping, stopping, work, IN_HAND};
use platform_scheduler::{JobConfig, JobHandler, JobKind, Scheduler};
use platform_sharding::{ShardConfig, ShardingCatalog};
use platform_tenant_routing::{TenantRouteConfig, TenantRouter, TenantRoutingDecision};
use platform_worker_runtime::WorkerRuntime;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, sleep_until, Duration, Instant};

const SERVICE_NAME: &str = "app-scheduler-worker";
/// Overdue tasks that one run of a job makes up for.
const TASKS_PER_TICK: usize = 16;
/// A lane that starts no job for this long hangs. Longer than any job takes.
const LANE_LIMIT: Duration = Duration::from_secs(600);
/// Connections to a shard besides those of the fleets.
const OTHER_CONNECTIONS: usize = 16;
const MOST_FLEETS_AT_ONCE: usize = 64;

#[derive(Clone)]
struct SchedulerProcessingConfig {
    database: Database,
    queues: Option<Arc<jobs::queues::QueueWorker>>,
    flights: Option<tokio::sync::watch::Receiver<bool>>,
    /// The shard, as the directory calls it.
    shard_id: String,
    /// Of this process; no other one has it.
    worker_id: String,
    realtime_url: Option<String>,
    lease_secs: i64,
    retry_delay_secs: i64,
    max_attempts: i32,
    job_time_limit: Duration,
    fleets_at_once: usize,
    /// Jobs that have to be on time look for work until their next run.
    keeps_looking: bool,
    /// The shard in the figures, if there are several.
    counted_as: Option<String>,
    /// What this lane does. Tasks of other types are left to their lane.
    task_types: Vec<&'static str>,
}

#[derive(Clone)]
struct SchedulerRouteSettings {
    tenant_id: String,
    shard_id: String,
    queue_name: String,
    region: String,
}

struct SchedulerBootstrapConfig {
    route: SchedulerRouteSettings,
    processing: SchedulerProcessingConfig,
    jobs: Vec<SchedulerJobSpec>,
}

#[derive(Debug, Clone, Copy)]
struct SchedulerJobSpec {
    task_type: &'static str,
    cadence_secs: u64,
}

struct TickRoute {
    tenant_id: String,
    shard_id: String,
    queue_name: String,
}

#[tokio::main]
async fn main() -> Result<(), String> {
    platform_observability::init(SERVICE_NAME);

    let run_once = bool_env("SCHEDULER_RUN_ONCE");
    jobs::accounts::warning_days()?;
    let job_specs = active_jobs()
        .map(|job| {
            bounded_env(job.interval_env, job.default_interval_seconds, 1).map(|cadence_secs| {
                SchedulerJobSpec {
                    task_type: job.task_type,
                    cadence_secs,
                }
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let jobs_without_work = JOBS
        .iter()
        .filter(|job| job.run.is_none())
        .map(|job| job.task_type)
        .collect::<Vec<_>>();
    let realtime_url = std::env::var("REALTIME_GATEWAY_URL")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let worker_id = std::env::var("SCHEDULER_WORKER_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "app-scheduler-worker".to_string());
    // Copies of the service usually share their settings.
    let worker_id = process_instance(&worker_id);
    let lease_secs = bounded_env("SCHED_TASK_LEASE_SECS", 30_i64, 5)?;
    let retry_delay_secs = bounded_env("SCHED_TASK_RETRY_DELAY_SECS", 15_i64, 1)?;
    let max_attempts = bounded_env("SCHED_TASK_MAX_ATTEMPTS", 3_i32, 1)?;
    let job_time_limit = Duration::from_secs(bounded_env("SCHED_JOB_TIME_LIMIT_SECS", 120_u64, 1)?);
    let fleets_at_once = bounded_env("SCHED_FLEETS_AT_ONCE", 16_usize, 1)?.min(MOST_FLEETS_AT_ONCE);
    let runtime_max_inflight = bounded_env("SCHED_RUNTIME_MAX_INFLIGHT", 32_usize, 1)?;
    let tenant_id = std::env::var("SCHED_TENANT_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "tenant-default".to_string());
    let queue_name = std::env::var("SCHED_QUEUE_NAME")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "scheduler.default".to_string());
    let region = std::env::var("SCHED_REGION")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "global".to_string());
    let shards = ShardRouter::from_environment().map_err(|error| {
        tracing::error!(service = SERVICE_NAME, %error, "the settings of the databases are not usable");
        format!("the settings of the databases are not usable: {error}")
    })?;
    shards.announce(SERVICE_NAME);

    tracing::info!(
        service = SERVICE_NAME,
        run_once,
        jobs = ?job_specs,
        ?jobs_without_work,
        has_realtime_url = realtime_url.is_some(),
        worker_id,
        lease_secs,
        retry_delay_secs,
        max_attempts,
        runtime_max_inflight,
        ?job_time_limit,
        fleets_at_once,
        tenant_id,
        shards = shards.shards().len(),
        queue_name,
        region,
        "scheduler worker started"
    );
    let shard_work = ShardWork {
        route: SchedulerRouteSettings {
            tenant_id,
            shard_id: String::new(),
            queue_name,
            region,
        },
        worker_id,
        realtime_url,
        lease_secs,
        retry_delay_secs,
        max_attempts,
        job_time_limit,
        fleets_at_once,
        run_once,
        runtime_max_inflight,
        jobs: job_specs,
    };
    if run_once {
        let failures = shards
            .once_per_shard(|shard| shard_work.clone().once(shard))
            .await;
        return if failures.is_empty() {
            Ok(())
        } else {
            Err(failures
                .iter()
                .map(|(shard_id, error)| format!("{shard_id}: {error}"))
                .collect::<Vec<_>>()
                .join("; "))
        };
    }
    shards.monitor().start()?;
    let lanes = shards.run_per_shard(stopping(), move |shard, _| shard_work.clone().run(shard));
    // A task ends itself when its time is over, and needs a little longer for that.
    finish_within(IN_HAND + Duration::from_secs(5), lanes).await;
    if is_stopping() {
        tracing::info!(service = SERVICE_NAME, "worker shutdown complete");
        return Ok(());
    }
    Err("the scheduler has no jobs".to_string())
}

/// What is done for every shard.
#[derive(Clone)]
struct ShardWork {
    route: SchedulerRouteSettings,
    worker_id: String,
    realtime_url: Option<String>,
    lease_secs: i64,
    retry_delay_secs: i64,
    max_attempts: i32,
    job_time_limit: Duration,
    fleets_at_once: usize,
    run_once: bool,
    runtime_max_inflight: usize,
    jobs: Vec<SchedulerJobSpec>,
}

impl ShardWork {
    async fn lane(&self, shard: &Shard, jobs: Vec<SchedulerJobSpec>) -> Result<Lane, String> {
        // One for each fleet, and those that all other jobs share.
        shard
            .database()
            .allow_connections(OTHER_CONNECTIONS + self.fleets_at_once);
        let route = SchedulerRouteSettings {
            shard_id: shard.shard_id().to_string(),
            ..self.route.clone()
        };
        let processing = SchedulerProcessingConfig {
            database: shard.database().clone(),
            flights: (!self.run_once && jobs.iter().any(|job| job.task_type == jobs::FLEETS))
                .then(|| shard.database().watch_flights()),
            queues: (!self.run_once && jobs.iter().any(|job| job.task_type == jobs::ORDERS))
                .then(|| Arc::new(jobs::queues::QueueWorker::new(shard.database()))),
            shard_id: shard.shard_id().to_string(),
            worker_id: self.worker_id.clone(),
            realtime_url: self.realtime_url.clone(),
            lease_secs: self.lease_secs,
            retry_delay_secs: self.retry_delay_secs,
            max_attempts: self.max_attempts,
            job_time_limit: self.job_time_limit,
            fleets_at_once: self.fleets_at_once,
            keeps_looking: !self.run_once,
            counted_as: work::current_shard(),
            task_types: jobs.iter().map(|job| job.task_type).collect(),
        };
        Lane::new(self.runtime_max_inflight, route, processing, jobs).await
    }

    /// A scheduler runs one of its jobs at a time, whoever starts them, so every
    /// lane has one of its own. Fleets and orders have to be on time, whatever
    /// another job is doing, or hangs in.
    async fn run(self, shard: Arc<Shard>) {
        let (beside, game): (Vec<_>, Vec<_>) = self
            .jobs
            .iter()
            .copied()
            .partition(|job| jobs::runs_beside_the_game(job.task_type));
        let (fleets, game): (Vec<_>, Vec<_>) = game
            .into_iter()
            .partition(|job| job.task_type == jobs::FLEETS);
        let (orders, game) = game
            .into_iter()
            .partition(|job| job.task_type == jobs::ORDERS);
        let lanes = async {
            let (fleets, orders, game, beside) = tokio::try_join!(
                self.lane(&shard, fleets),
                self.lane(&shard, orders),
                self.lane(&shard, game),
                self.lane(&shard, beside)
            )?;
            tokio::try_join!(
                fleets.run("fleets"),
                orders.run("orders"),
                game.run("game"),
                beside.run("beside")
            )
            .map(|_| ())
        };
        if let Err(error) = lanes.await {
            tracing::error!(service = SERVICE_NAME, %error, "no jobs run for this shard");
        }
    }

    /// Every job once, in turn.
    async fn once(self, shard: Arc<Shard>) -> Result<(), String> {
        let Lane {
            scheduler,
            lease_coordinator,
            runtime,
            jobs,
        } = self.lane(&shard, self.jobs.clone()).await?;
        let mut failures = Vec::new();
        for job_id in jobs.iter().map(|job| job.task_type) {
            if let Err(error) = trigger_platform_job(&scheduler, job_id).await {
                tracing::error!(service = SERVICE_NAME, job_id, %error, "run-once job failed");
                failures.push(format!("{job_id}: {error}"));
            }
            platform_observability::emit_consensus_snapshot(
                SERVICE_NAME,
                lease_coordinator.as_ref(),
                jobs.len(),
            )
            .await;
        }
        runtime.shutdown(Duration::from_secs(5)).await;
        sleep(Duration::from_millis(25)).await;
        if failures.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "run-once scheduler failures: {}",
                failures.join("; ")
            ))
        }
    }
}

/// Jobs that run one after the other, with a scheduler of their own.
struct Lane {
    scheduler: Arc<Scheduler>,
    lease_coordinator: Arc<LeaseCoordinator>,
    runtime: Arc<WorkerRuntime>,
    jobs: Vec<SchedulerJobSpec>,
}

impl Lane {
    async fn new(
        max_inflight: usize,
        route: SchedulerRouteSettings,
        processing: SchedulerProcessingConfig,
        jobs: Vec<SchedulerJobSpec>,
    ) -> Result<Self, String> {
        let lease_coordinator = Arc::new(LeaseCoordinator::new());
        let runtime = Arc::new(WorkerRuntime::current(max_inflight));
        let config = SchedulerBootstrapConfig {
            route,
            processing,
            jobs: jobs.clone(),
        };
        let scheduler = bootstrap_platform_scheduler(
            Arc::clone(&lease_coordinator),
            Arc::clone(&runtime),
            config,
        )
        .await
        .map_err(|error| {
            tracing::error!(service = SERVICE_NAME, %error, "failed to initialize platform scheduler");
            format!("failed to initialize platform scheduler: {error}")
        })?;
        Ok(Self {
            scheduler,
            lease_coordinator,
            runtime,
            jobs,
        })
    }

    /// Always the job that has been due the longest, until told to stop.
    async fn run(self, name: &str) -> Result<(), String> {
        let mut stop = stopping();
        let job_count = self.jobs.len();
        let start = Instant::now();
        let mut due = self
            .jobs
            .into_iter()
            .map(|job| (start, job))
            .collect::<Vec<_>>();
        loop {
            let Some((at, job)) = due.iter_mut().min_by_key(|(at, _)| *at) else {
                return Err("the scheduler has no jobs".to_string());
            };
            work::beat(name, LANE_LIMIT);
            tokio::select! {
                biased;
                _ = stop.wait_for(|stopping| *stopping) => return Ok(()),
                () = sleep_until(*at) => {}
            }
            work::started_late_by(job.task_type, at.elapsed());
            let next = Instant::now() + until_next_run(since_1970(), job.cadence_secs);
            trigger_recurring_platform_job(&self.scheduler, job.task_type).await;
            // Runs that were missed while another job was busy are not made up for.
            *at = next.max(Instant::now());
            platform_observability::emit_consensus_snapshot(
                SERVICE_NAME,
                self.lease_coordinator.as_ref(),
                job_count,
            )
            .await;
        }
    }
}

async fn trigger_platform_job(scheduler: &Scheduler, job_id: &str) -> Result<(), String> {
    scheduler
        .trigger_job(job_id)
        .await
        .map_err(|error| error.to_string())
}

async fn trigger_recurring_platform_job(scheduler: &Scheduler, job_id: &str) {
    if let Err(error) = trigger_platform_job(scheduler, job_id).await {
        tracing::warn!(
            service = SERVICE_NAME,
            job_id,
            %error,
            "platform scheduler trigger failed"
        );
    }
}

async fn bootstrap_platform_scheduler(
    lease_coordinator: Arc<LeaseCoordinator>,
    runtime: Arc<WorkerRuntime>,
    config: SchedulerBootstrapConfig,
) -> Result<Arc<Scheduler>, String> {
    let SchedulerBootstrapConfig {
        route,
        processing,
        jobs,
    } = config;
    let tenant_router = Arc::new(TenantRouter::with_leases(Arc::clone(&lease_coordinator)));
    let catalog = Arc::new(ShardingCatalog::new());
    catalog
        .register_shard(ShardConfig {
            shard_id: route.shard_id.clone(),
            region: route.region.clone(),
            allowed_tenants: HashSet::from_iter(vec![route.tenant_id.clone()]),
            consensus_resource: Some(format!("scheduler-shard:{}", route.shard_id)),
        })
        .await;
    tenant_router
        .register(TenantRouteConfig {
            tenant_id: route.tenant_id.clone(),
            shard_id: route.shard_id.clone(),
            queue_name: route.queue_name.clone(),
            region: route.region.clone(),
            max_inflight: 8,
            max_per_second: 0,
            consensus_resource: Some(format!("scheduler-tenant:{}", route.tenant_id)),
            lease_ttl: Duration::from_secs(processing.lease_secs.max(1) as u64),
        })
        .await;

    let scheduler = Arc::new(Scheduler::new(tenant_router, catalog));
    for job in jobs {
        register_scheduler_job(
            Arc::clone(&scheduler),
            Arc::clone(&runtime),
            job,
            &route,
            processing.clone(),
        )
        .await?;
    }

    Ok(scheduler)
}

async fn register_scheduler_job(
    scheduler: Arc<Scheduler>,
    runtime: Arc<WorkerRuntime>,
    job: SchedulerJobSpec,
    route: &SchedulerRouteSettings,
    processing: SchedulerProcessingConfig,
) -> Result<(), String> {
    let task_type_owned = job.task_type.to_string();
    let task_type_for_handler = task_type_owned.clone();
    let handler: JobHandler = Arc::new(move |decision: TenantRoutingDecision| {
        let task_type = task_type_for_handler.clone();
        let runtime = Arc::clone(&runtime);
        let processing = processing.clone();
        Box::pin(async move {
            let tenant_id = decision.tenant_id().to_string();
            let shard_id = decision.route.shard_id.clone();
            let queue_name = decision.route.queue_name.clone();
            let context = decision.guard.context().clone();
            let tick_route = TickRoute {
                tenant_id,
                shard_id,
                queue_name,
            };
            let (done_tx, done_rx) = oneshot::channel::<Result<(), String>>();
            runtime
                .spawn_tenant_task(context, async move {
                    let tick = enqueue_and_process_tick(
                        &processing,
                        &task_type,
                        job.cadence_secs,
                        &tick_route,
                    );
                    let result =
                        work::on_shard(processing.counted_as.clone(), work::run(&task_type, tick))
                            .await;
                    let runtime_result = result
                        .as_ref()
                        .map(|_| ())
                        .map_err(|error| anyhow::anyhow!(error.clone()));
                    let _ = done_tx.send(result);
                    runtime_result
                })
                .map_err(|error| anyhow::anyhow!("runtime schedule failure: {error}"))?;
            done_rx
                .await
                .map_err(|error| anyhow::anyhow!("runtime task ended without result: {error}"))?
                .map_err(anyhow::Error::msg)
        })
    });
    let config = JobConfig {
        job_id: task_type_owned.clone(),
        tenant_id: route.tenant_id.clone(),
        description: format!("{task_type_owned} scheduler job"),
        shard_id: route.shard_id.clone(),
        interval: Duration::from_secs(job.cadence_secs.max(1)),
        kind: JobKind::Recurring,
        priority: 100,
        max_failures: 0,
    };
    scheduler
        .register_job(config, handler)
        .await
        .map_err(|error| format!("register {task_type_owned}: {error}"))
}

async fn enqueue_and_process_tick(
    processing: &SchedulerProcessingConfig,
    task_type: &str,
    cadence_secs: u64,
    route: &TickRoute,
) -> Result<(), String> {
    tracing::info!(service = SERVICE_NAME, task_type, "tick start");
    tracing::debug!(
        service = SERVICE_NAME,
        task_type,
        tenant_id = route.tenant_id,
        shard_id = route.shard_id,
        queue_name = route.queue_name,
        "platform scheduler decision acquired"
    );

    let run_at_unix = unix_timestamp();
    let task_key = scheduler_task_key(task_type, run_at_unix, cadence_secs);
    processing
        .database
        .enqueue_scheduled_task(platform_db::ScheduledTaskCreateInput {
            task_type: task_type.to_string(),
            payload: serde_json::json!({
                "taskType": task_type,
                "scheduledAtUnix": run_at_unix,
                "cadenceSecs": cadence_secs,
                "cadenceBucket": run_at_unix / cadence_secs.max(1) as i64
            }),
            run_at_unix,
            task_key: Some(task_key),
        })
        .await
        .map_err(|error| format!("failed enqueue scheduled task {task_type}: {error}"))?;

    let mut failures = Vec::new();
    // One at a time: a claim runs out, and only the running task renews its own.
    for _ in 0..TASKS_PER_TICK {
        if is_stopping() {
            break;
        }
        let claimed = processing
            .database
            .claim_due_scheduled_tasks_of(
                &processing.worker_id,
                &processing.task_types,
                1,
                processing.lease_secs,
            )
            .await
            .map_err(|error| format!("failed claim due scheduled tasks: {error}"))?;
        let Some(task) = claimed.first() else {
            break;
        };
        if let Some(url) = processing.realtime_url.as_deref() {
            publish_ops_event(
                url,
                "scheduler.claim",
                &serde_json::json!({
                    "shardId": processing.shard_id,
                    "workerId": processing.worker_id,
                    "count": claimed.len()
                }),
            )
            .await;
        }
        if let Err(error) = process_claimed_task(processing, task).await {
            failures.push(format!("task {} ({}): {error}", task.id, task.task_type));
        }
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// How the work of a task ended.
enum TaskEnd {
    Done(jobs::ProcessedTask),
    Failed(String),
    /// Another scheduler has the task by now, and records its end.
    Lost,
    /// The service stops. Whoever claims the task after its lease does it again.
    Left,
}

/// Does the work of a task on a task of its own: one that panics or takes too
/// long has failed, and the next job runs. The claim is renewed meanwhile, so
/// another scheduler takes over only when this one is gone.
async fn run_task(processing: &SchedulerProcessingConfig, task: &ScheduledTaskRow) -> TaskEnd {
    let (settings, work) = (processing.clone(), task.clone());
    let mut running = tokio::spawn(async move {
        let context = JobContext {
            database: &settings.database,
            queues: settings.queues.as_deref(),
            flights: settings.flights.as_ref(),
            shard_id: &settings.shard_id,
            payload: &work.payload,
            worker_id: &settings.worker_id,
            lease_seconds: settings.lease_secs,
            fleets_at_once: settings.fleets_at_once,
            look_until: settings.keeps_looking.then(|| {
                let cadence = work.payload["cadenceSecs"].as_u64().unwrap_or(1);
                look_until(since_1970(), cadence, settings.job_time_limit)
            }),
        };
        process_task(&work.task_type, context).await
    });
    let limit = sleep(processing.job_time_limit);
    let service_ends = async {
        let mut stop = stopping();
        let _ = stop.wait_for(|stopping| *stopping).await;
        sleep(IN_HAND).await;
    };
    tokio::pin!(limit, service_ends);
    let every = Duration::from_millis((processing.lease_secs.max(5) as u64) * 1_000 / 3);
    let mut renewal = tokio::time::interval_at(Instant::now() + every, every);
    renewal.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // By this clock the claim is good until then, whether or not the database answers.
    let lease = Duration::from_secs(processing.lease_secs.max(5) as u64);
    let mut held_until = Instant::now() + lease;
    loop {
        tokio::select! {
            ended = &mut running => return match ended {
                Ok(Ok(processed)) => TaskEnd::Done(processed),
                Ok(Err(error)) => TaskEnd::Failed(error),
                Err(error) => TaskEnd::Failed(format!("the job ended early: {error}")),
            },
            () = &mut limit => {
                stop(processing, &mut running).await;
                return TaskEnd::Failed(format!(
                    "the job was stopped after {} seconds",
                    processing.job_time_limit.as_secs()
                ));
            }
            () = &mut service_ends => {
                stop(processing, &mut running).await;
                return TaskEnd::Left;
            }
            _ = renewal.tick() => {
                let asked = Instant::now();
                let renewed = tokio::time::timeout_at(
                    held_until,
                    processing.database.renew_claimed_task(task, processing.lease_secs),
                )
                .await;
                match renewed {
                    Ok(Ok(true)) => held_until = asked + lease,
                    Ok(Err(error)) if Instant::now() < held_until => {
                        tracing::warn!(service = SERVICE_NAME, task_id = task.id, %error,
                            "the claim of a task could not be renewed yet");
                    }
                    _ => {
                        stop(processing, &mut running).await;
                        return TaskEnd::Lost;
                    }
                }
            }
        }
    }
}

/// Ends work that has taken too long, together with what the database is still
/// doing for it.
async fn stop<T>(processing: &SchedulerProcessingConfig, running: &mut JoinHandle<T>) {
    running.abort();
    // Until then it holds its connection. Work that never waits cannot be
    // stopped, and is not waited for.
    let _ = tokio::time::timeout(Duration::from_secs(1), running).await;
    processing.database.end_stopped_work().await;
}

async fn process_claimed_task(
    processing: &SchedulerProcessingConfig,
    task: &ScheduledTaskRow,
) -> Result<serde_json::Value, String> {
    let realtime_url = processing.realtime_url.as_deref();
    let processed = match run_task(processing, task).await {
        TaskEnd::Done(processed) => processed,
        TaskEnd::Lost => return Err(lost(task)),
        TaskEnd::Left => return Err("the service stops; the task is left to its lease".to_string()),
        TaskEnd::Failed(process_error) => {
            let lifecycle_error = record_task_failure(processing, task, &process_error)
                .await
                .err();
            tracing::warn!(
                service = SERVICE_NAME,
                task_id = task.id,
                task_type = %task.task_type,
                error = %process_error,
                "scheduled task side effects failed"
            );
            if let Some(url) = realtime_url {
                publish_ops_event(
                    url,
                    "scheduler.task_failed",
                    &serde_json::json!({
                        "shardId": processing.shard_id,
                        "taskId": task.id,
                        "taskType": task.task_type,
                        "error": process_error
                    }),
                )
                .await;
            }
            return Err(match lifecycle_error {
                Some(error) => format!("{process_error}; {error}"),
                None => process_error,
            });
        }
    };

    match processing.database.complete_claimed_task(task).await {
        Ok(true) => {}
        Ok(false) => return Err(lost(task)),
        Err(error) => {
            let completion_error = format!(
                "failed to persist completion for scheduled task {}: {error}",
                task.id
            );
            let lifecycle_error = record_task_failure(processing, task, &completion_error)
                .await
                .err();
            return Err(match lifecycle_error {
                Some(error) => format!("{completion_error}; {error}"),
                None => completion_error,
            });
        }
    }

    tracing::info!(
        service = SERVICE_NAME,
        task_id = task.id,
        task_type = %task.task_type,
        result = %processed.result,
        completions = processed.completions.len(),
        "scheduled task completed"
    );
    if let Some(url) = realtime_url {
        publish_ops_event(
            url,
            "scheduler.task_completed",
            &serde_json::json!({
                "shardId": processing.shard_id,
                "taskId": task.id,
                "taskType": task.task_type,
                "result": processed.result
            }),
        )
        .await;
    }
    Ok(processed.result)
}

fn lost(task: &ScheduledTaskRow) -> String {
    format!(
        "another scheduler took over task {} meanwhile and records its end",
        task.id
    )
}

async fn record_task_failure(
    processing: &SchedulerProcessingConfig,
    task: &ScheduledTaskRow,
    error_message: &str,
) -> Result<(), String> {
    match processing
        .database
        .fail_claimed_task(
            task,
            error_message,
            processing.retry_delay_secs,
            processing.max_attempts,
        )
        .await
    {
        Ok(true) => Ok(()),
        Ok(false) => Err(lost(task)),
        Err(error) => Err(format!(
            "failed to persist retry state for scheduled task {}: {error}",
            task.id
        )),
    }
}

async fn publish_ops_event(base_url: &str, event_type: &str, payload: &serde_json::Value) {
    let event = platform_events::build_event(event_type, payload);
    if let Err(error) = platform_events::publish_http(base_url, "ops.scheduler", &event).await {
        tracing::warn!(
            service = SERVICE_NAME,
            event_type,
            %error,
            "failed to publish scheduler operations event"
        );
    }
}

fn bool_env(key: &str) -> bool {
    std::env::var(key)
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn bounded_env<T>(key: &str, default: T, minimum: T) -> Result<T, String>
where
    T: std::str::FromStr + PartialOrd + std::fmt::Display,
    T::Err: std::fmt::Display,
{
    debug_assert!(default >= minimum);
    match std::env::var(key) {
        Ok(raw) => parse_bounded_value(key, &raw, minimum),
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err(format!("{key} must contain a valid numeric value"))
        }
    }
}

fn parse_bounded_value<T>(key: &str, raw: &str, minimum: T) -> Result<T, String>
where
    T: std::str::FromStr + PartialOrd + std::fmt::Display,
    T::Err: std::fmt::Display,
{
    let value = raw
        .parse::<T>()
        .map_err(|error| format!("{key} has invalid value {raw:?}: {error}"))?;
    if value < minimum {
        return Err(format!(
            "{key} must be at least {minimum}; received {value}"
        ));
    }
    Ok(value)
}

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// From a moment since 1970 to the next run of a job: just after the start of
/// the next interval of its task key. Counting the interval from the last run
/// instead, two runs could fall into one interval, where the second does nothing,
/// and fleets then waited for twice as long.
fn until_next_run(now: Duration, cadence_secs: u64) -> Duration {
    // A timer may be early by a little.
    const MARGIN: Duration = Duration::from_millis(20);
    let cadence = cadence_secs.max(1);
    let next = Duration::from_secs((now.as_secs() / cadence + 1) * cadence);
    next - now + MARGIN
}

/// Until when a job that has to be on time goes on looking for work: the start
/// of a later run. Between two runs nobody looks, so they are not all short. It
/// never takes so long that it would be stopped.
fn look_until(now: Duration, cadence_secs: u64, job_time_limit: Duration) -> Instant {
    const SHORTEST: Duration = Duration::from_secs(10);
    let until = until_next_run(now, cadence_secs).max(SHORTEST);
    Instant::now() + until.min(job_time_limit / 2)
}

fn since_1970() -> Duration {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
}

fn scheduler_task_key(task_type: &str, run_at_unix: i64, cadence_secs: u64) -> String {
    let cadence_bucket = run_at_unix / cadence_secs.max(1) as i64;
    format!("{task_type}:{cadence_bucket}")
}

#[cfg(test)]
mod tests {
    use super::{
        active_jobs, parse_bounded_value, process_claimed_task, scheduler_task_key, JobContext,
        SchedulerProcessingConfig, JOBS,
    };
    use crate::jobs::queues::gameplay_process_payload;
    use crate::jobs::ProcessedTask;
    use platform_db::{
        AccountCreateInput, Database, GameplayCompletion, GameplayCompletionKind,
        GameplayProcessResult, GameplayQueueInput, ScheduledTaskCreateInput,
    };
    use std::time::Duration;

    async fn process_task(
        database: &Database,
        task_type: &str,
        payload: &serde_json::Value,
        worker_id: &str,
        lease_seconds: i64,
    ) -> Result<ProcessedTask, String> {
        let context = JobContext {
            database,
            queues: None,
            flights: None,
            shard_id: "shard-1",
            payload,
            worker_id,
            lease_seconds,
            fleets_at_once: 8,
            look_until: None,
        };
        super::process_task(task_type, context).await
    }

    fn processing(database: &Database, worker_id: &str) -> SchedulerProcessingConfig {
        SchedulerProcessingConfig {
            database: database.clone(),
            queues: None,
            flights: None,
            shard_id: "shard-1".to_string(),
            worker_id: worker_id.to_string(),
            realtime_url: None,
            lease_secs: 30,
            retry_delay_secs: 1,
            max_attempts: 3,
            counted_as: None,
            job_time_limit: Duration::from_secs(60),
            fleets_at_once: 8,
            keeps_looking: false,
            task_types: Vec::new(),
        }
    }

    fn disconnected_database() -> Database {
        Database::from_database_url(
            "postgres://scheduler:scheduler@127.0.0.1:1/scheduler?connect_timeout=1",
        )
        .expect("syntactically valid disconnected database")
    }

    fn completion(kind: GameplayCompletionKind) -> GameplayCompletion {
        GameplayCompletion {
            kind,
            is_demolition: false,
            queue_id: "queue-7".to_string(),
            user_id: "user-3".to_string(),
            planet_id: "planet-9".to_string(),
            item_type: "metal_mine".to_string(),
            target_level: Some(4),
            quantity: None,
            score_delta: 12,
        }
    }

    fn building_input(user_id: &str, planet_id: &str, target_level: i32) -> GameplayQueueInput {
        GameplayQueueInput {
            user_id: user_id.to_string(),
            planet_id: planet_id.to_string(),
            item_type: "metal_mine".to_string(),
            target_level: Some(target_level),
            quantity: None,
            metal_cost: 0,
            crystal_cost: 0,
            deuterium_cost: 0,
            energy_required: 0,
            duration_seconds: 1,
        }
    }

    #[test]
    fn scheduler_task_key_is_stable_for_same_bucket() {
        let first = scheduler_task_key("scheduler.game_loop", 1700000010, 5);
        let second = scheduler_task_key("scheduler.game_loop", 1700000014, 5);
        assert_eq!(first, second);
    }

    #[test]
    fn every_run_has_a_task_of_its_own() {
        for cadence in [1, 5, 10, 900] {
            for start in [0, 1, 17, 499, 980, 999] {
                let mut now = Duration::from_millis(1_700_000_009_000 + start);
                for run in 0..200_u64 {
                    // A run starts a little late, now more and now less.
                    let next = now
                        + super::until_next_run(now, cadence)
                        + Duration::from_millis(run * 7 % 13);
                    let bucket = |at: Duration| at.as_secs() / cadence;
                    assert_eq!(bucket(next), bucket(now) + 1, "{now:?}, every {cadence} s");
                    now = next;
                }
            }
        }
    }

    #[test]
    fn scheduler_task_key_changes_for_next_bucket() {
        let first = scheduler_task_key("scheduler.game_loop", 1700000014, 5);
        let second = scheduler_task_key("scheduler.game_loop", 1700000015, 5);
        assert_ne!(first, second);
    }

    #[test]
    fn every_job_is_registered_once_and_only_jobs_with_work_run() {
        let types = JOBS.map(|job| job.task_type);
        assert_eq!(
            types,
            [
                "scheduler.vacations",
                "scheduler.game_loop",
                "scheduler.fleet",
                "scheduler.moon_destroy",
                "scheduler.missiles",
                "scheduler.alliance_wars",
                "scheduler.shard_health",
                "scheduler.market",
                "scheduler.storage",
                "scheduler.universe_merge",
                "scheduler.rankings",
                "scheduler.achievements",
                "scheduler.payments",
                "scheduler.anticheat",
                "scheduler.staff",
                "scheduler.ads",
                "scheduler.accounts",
            ]
        );
        let intervals = JOBS
            .iter()
            .map(|job| job.interval_env)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(intervals.len(), JOBS.len());
        assert!(JOBS.iter().all(|job| job.default_interval_seconds >= 1));
        assert!(active_jobs().all(|job| job.run.is_some()));
        assert!(active_jobs().count() >= 4);
    }

    #[tokio::test]
    async fn a_job_without_work_does_not_report_success() {
        for job in JOBS.iter().filter(|job| job.run.is_none()) {
            let error = process_task(
                &disconnected_database(),
                job.task_type,
                &serde_json::json!({}),
                "scheduler-unit-worker",
                30,
            )
            .await
            .expect_err("nothing was done");
            assert!(error.contains("unsupported task type"));
        }
    }

    #[test]
    fn scheduler_numeric_configuration_rejects_invalid_and_unsafe_bounds() {
        assert_eq!(
            parse_bounded_value::<u64>("GAME_LOOP_INTERVAL_SECS", "1", 1).unwrap(),
            1
        );
        assert!(
            parse_bounded_value::<u64>("GAME_LOOP_INTERVAL_SECS", "0", 1)
                .unwrap_err()
                .contains("must be at least 1")
        );
        assert!(parse_bounded_value::<i64>("SCHED_TASK_LEASE_SECS", "4", 5)
            .unwrap_err()
            .contains("must be at least 5"));
        assert!(
            parse_bounded_value::<usize>("SCHED_RUNTIME_MAX_INFLIGHT", "invalid", 1)
                .unwrap_err()
                .contains("has invalid value")
        );
    }

    #[test]
    fn gameplay_payload_preserves_exact_counts_and_completion_facts() {
        let completion = completion(GameplayCompletionKind::Building);
        let result = GameplayProcessResult {
            buildings: 1,
            research: 0,
            ships: 0,
            failed: 4,
            completions: vec![completion],
        };
        let payload = gameplay_process_payload(&result, &serde_json::json!({"cadenceBucket": 11}));

        assert_eq!(payload["kind"], "gameplay_queue_tick");
        assert_eq!(payload["counts"]["buildings"], 1);
        assert_eq!(payload["counts"]["research"], 0);
        assert_eq!(payload["counts"]["ships"], 0);
        assert_eq!(payload["counts"]["failed"], 4);
        assert_eq!(payload["counts"]["completed"], 1);
        assert_eq!(payload["completions"][0]["kind"], "building");
        assert_eq!(payload["completions"][0]["queueId"], "queue-7");
        assert_eq!(payload["completions"][0]["userId"], "user-3");
        assert_eq!(payload["completions"][0]["planetId"], "planet-9");
        assert_eq!(payload["completions"][0]["targetLevel"], 4);
        assert_eq!(payload["completions"][0]["isDemolition"], false);
        assert_eq!(payload["completions"][0]["scoreDelta"], 12);
        assert_eq!(payload["scheduled"]["cadenceBucket"], 11);
    }

    #[test]
    fn gameplay_payload_distinguishes_demolition_to_zero() {
        let removal = GameplayCompletion {
            is_demolition: true,
            target_level: Some(0),
            score_delta: -12,
            ..completion(GameplayCompletionKind::Building)
        };
        let payload = crate::jobs::queues::gameplay_completion_payload(&removal);
        assert_eq!(payload["kind"], "building");
        assert_eq!(payload["isDemolition"], true);
        assert_eq!(payload["targetLevel"], 0);
        assert_eq!(payload["scoreDelta"], -12);
    }

    #[tokio::test]
    async fn authoritative_fleet_and_moon_processing_propagate_repository_failure() {
        let database = disconnected_database();
        for task_type in ["scheduler.fleet", "scheduler.moon_destroy"] {
            let error = process_task(
                &database,
                task_type,
                &serde_json::json!({"tick": 1}),
                "scheduler-unit-worker",
                30,
            )
            .await
            .expect_err("unreachable repository must fail processing");
            assert!(
                error.contains("authoritative fleet processing failed"),
                "{task_type}: {error}"
            );
        }
    }

    #[tokio::test]
    async fn authoritative_game_loop_propagates_repository_failure() {
        let error = process_task(
            &disconnected_database(),
            "scheduler.game_loop",
            &serde_json::json!({}),
            "scheduler-unit-worker",
            30,
        )
        .await
        .expect_err("unreachable repository must fail processing");
        assert!(error.contains("authoritative gameplay processing failed"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn scheduler_completes_after_effects_and_retries_failures_exactly_once() {
        let db = platform_testkit::TestDatabase::create().await;
        let database = db.database();
        database
            .gameplay_repository_ready()
            .await
            .expect("authoritative gameplay repository");
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let account = database
            .register_account_with_starting_state(AccountCreateInput {
                username: format!("Scheduler{nonce}"),
                email: format!("scheduler-{nonce}@example.com"),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .expect("scheduler test account");
        let planet = database
            .gameplay_planets_for_user(&account.id)
            .await
            .expect("scheduler test planet")
            .remove(0);
        database
            .gameplay_enqueue_building(&building_input(&account.id, &planet.id, 1))
            .await
            .expect("due building queue");
        tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;

        let success_key = format!("scheduler-pg-success-{nonce}");
        let scheduled = database
            .enqueue_scheduled_task(ScheduledTaskCreateInput {
                task_type: "scheduler.game_loop".to_string(),
                payload: serde_json::json!({"test": "effect-before-completion"}),
                run_at_unix: super::unix_timestamp(),
                task_key: Some(success_key.clone()),
            })
            .await
            .expect("scheduled game-loop task");
        let task = database
            .claim_due_scheduled_tasks("scheduler-pg-worker", 16, 5)
            .await
            .expect("claim scheduled game-loop task")
            .into_iter()
            .find(|task| task.id == scheduled.id)
            .expect("claimed exact scheduled game-loop task");
        let result = process_claimed_task(&processing(&database, "scheduler-pg-worker"), &task)
            .await
            .expect("authoritative scheduler completion");
        assert_eq!(result["counts"]["buildings"], 1);
        assert_eq!(result["counts"]["completed"], 1);
        assert_eq!(result["completions"][0]["targetLevel"], 1);
        assert_eq!(
            database
                .gameplay_planet_for_user(&account.id, &planet.id)
                .await
                .unwrap()
                .unwrap()
                .buildings["metal_mine"],
            1,
            "scheduled task may complete only after the authoritative effect"
        );
        assert!(database
            .claim_due_scheduled_tasks("scheduler-pg-reclaim", 16, 5)
            .await
            .unwrap()
            .into_iter()
            .all(|task| task.id != scheduled.id));
        let persisted = database
            .enqueue_scheduled_task(ScheduledTaskCreateInput {
                task_type: "scheduler.game_loop".to_string(),
                payload: serde_json::json!({"test": "effect-before-completion"}),
                run_at_unix: super::unix_timestamp(),
                task_key: Some(success_key),
            })
            .await
            .expect("read completed task through idempotent enqueue");
        assert_eq!(persisted.id, scheduled.id);
        assert_eq!(persisted.status, "completed");

        database
            .gameplay_enqueue_building(&building_input(&account.id, &planet.id, 2))
            .await
            .expect("second due building queue");
        tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
        let worker_a_payload = serde_json::json!({"worker": "a"});
        let concurrent_a = process_task(
            &database,
            "scheduler.game_loop",
            &worker_a_payload,
            "scheduler-pg-worker-a",
            30,
        );
        let restarted = db.database();
        let worker_b_payload = serde_json::json!({"worker": "b"});
        let concurrent_b = process_task(
            &restarted,
            "scheduler.game_loop",
            &worker_b_payload,
            "scheduler-pg-worker-b",
            30,
        );
        let (first, second) = tokio::join!(concurrent_a, concurrent_b);
        let first = first.expect("first concurrent processing pass");
        let second = second.expect("second concurrent processing pass");
        assert_eq!(
            first.result["counts"]["buildings"].as_u64().unwrap()
                + second.result["counts"]["buildings"].as_u64().unwrap(),
            1,
            "FOR UPDATE SKIP LOCKED must apply a due row exactly once"
        );
        let second_restart = db.database();
        let restart_payload = serde_json::json!({"worker": "restart"});
        let replay = process_task(
            &second_restart,
            "scheduler.game_loop",
            &restart_payload,
            "scheduler-pg-worker-restart",
            30,
        )
        .await
        .expect("restart replay");
        assert_eq!(replay.result["counts"]["completed"], 0);
        assert!(replay.completions.is_empty());

        let unsupported = database
            .enqueue_scheduled_task(ScheduledTaskCreateInput {
                task_type: "scheduler.unsupported".to_string(),
                payload: serde_json::json!({}),
                run_at_unix: super::unix_timestamp(),
                task_key: Some(format!("scheduler-pg-failure-{nonce}")),
            })
            .await
            .expect("unsupported scheduled task");
        let failed = database
            .claim_due_scheduled_tasks("scheduler-pg-failure", 16, 5)
            .await
            .expect("claim unsupported task")
            .into_iter()
            .find(|task| task.id == unsupported.id)
            .expect("claimed unsupported task");
        let error = process_claimed_task(&processing(&database, "scheduler-pg-failure"), &failed)
            .await
            .expect_err("processing failure must propagate");
        assert!(error.contains("unsupported task type"));
        tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
        let retry = database
            .claim_due_scheduled_tasks("scheduler-pg-retry", 16, 5)
            .await
            .expect("claim retry task")
            .into_iter()
            .find(|task| task.id == unsupported.id)
            .expect("failed task must become retryable");
        assert_eq!(retry.attempt_count, 1);
        assert_eq!(retry.status, "running");
    }
}
