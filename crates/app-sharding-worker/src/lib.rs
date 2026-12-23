//! What the sharding service does, in loops of their own: one that fails or
//! hangs does not hold up the others.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use platform_db::{
    process_instance, Lease, MigrationStep, Shard, ShardMigrationRun, ShardMove, ShardMovePhase,
    ShardRouter, ShardServerUpsert, UniverseMover,
};
use platform_observability::work::{self, beat};
use platform_observability::Figure;
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::task::JoinSet;

pub const SERVICE_NAME: &str = "app-sharding-worker";

const MEASURE_PAUSE: Duration = Duration::from_secs(10);
const MEASURE_LIMIT: Duration = Duration::from_secs(10);
const COPY_PAUSE: Duration = Duration::from_secs(3);
const COPY_LIMIT: Duration = Duration::from_secs(30);
const ORDER_PAUSE: Duration = Duration::from_secs(2);
const MESSAGE_PAUSE: Duration = Duration::from_secs(15);
const MIGRATION_LEASE: &str = "shard-migrations";
const MIGRATION_LEASE_TIME: Duration = Duration::from_secs(60);
const MESSAGE_LEASE_SECONDS: i64 = 30;
/// After this long without a word from the directory the service is not ready.
const LONGEST_SILENCE: Duration = Duration::from_secs(60);
/// Longer than a round of these loops takes. A loop that is silent for so long
/// counts as stopped.
const QUICK_ROUND: Duration = Duration::from_secs(180);
const REGISTRY_ROUND: Duration = Duration::from_secs(600);
/// A round holds a whole move, or all migrations that wait. How long a move takes
/// is told by its own figures.
const LONG_ROUND: Duration = Duration::from_secs(6 * 3_600);
/// Of what the migration script printed, for staff.
const ERROR_CHARACTERS: usize = 2_000;

pub struct Settings {
    /// The program and its arguments. It gets the connection as `PG*` variables.
    pub migration_command: Vec<String>,
    pub migration_steps: PathBuf,
    pub endpoint: String,
    pub region: String,
    pub capacity: i64,
    pub stale_after_seconds: i64,
    pub realtime_url: Option<String>,
}

pub struct ShardKeeper {
    shards: ShardRouter,
    mover: Option<UniverseMover>,
    settings: Settings,
    steps: Vec<MigrationStep>,
    worker_id: String,
    last_directory_answer: Mutex<Instant>,
    /// What does not work now, by task and shard.
    problems: Mutex<BTreeMap<String, String>>,
}

/// The steps of a directory, as the migration script names them.
fn steps_in(directory: &Path) -> Result<Vec<MigrationStep>, String> {
    let entries = std::fs::read_dir(directory)
        .map_err(|error| format!("{}: {error}", directory.display()))?;
    let mut steps = Vec::new();
    for entry in entries {
        let filename = entry
            .map_err(|error| error.to_string())?
            .file_name()
            .to_string_lossy()
            .into_owned();
        let Some((number, _)) = filename.split_once('_') else {
            continue;
        };
        if let (true, Ok(version)) = (filename.ends_with(".sql"), number.parse()) {
            steps.push(MigrationStep { version, filename });
        }
    }
    if steps.is_empty() {
        return Err(format!("{} holds no migrations", directory.display()));
    }
    steps.sort();
    Ok(steps)
}

impl ShardKeeper {
    pub fn new(
        shards: ShardRouter,
        mover: Option<UniverseMover>,
        settings: Settings,
    ) -> Result<Arc<Self>, String> {
        if settings.migration_command.is_empty() {
            return Err("no command for migrations is configured".to_string());
        }
        Ok(Arc::new(Self {
            steps: steps_in(&settings.migration_steps)?,
            shards,
            mover,
            settings,
            worker_id: process_instance("sharding"),
            last_directory_answer: Mutex::new(Instant::now()),
            problems: Mutex::default(),
        }))
    }

    /// Until `stop` is true. A move or migration under way ends with the process
    /// and goes on in the next one.
    pub async fn run(self: &Arc<Self>, stop: watch::Receiver<bool>) {
        let mut loops = JoinSet::new();
        for shard in self.shards.shards() {
            let (this, shard) = (self.clone(), shard.clone());
            let name = format!("measure {}", shard.shard_id());
            loops.spawn(repeat(
                name,
                QUICK_ROUND,
                stop.clone(),
                MEASURE_PAUSE,
                move || {
                    let (this, shard) = (this.clone(), shard.clone());
                    async move { this.measure(&shard).await }
                },
            ));
        }
        if let Some(mover) = &self.mover {
            for shard in &self.shards.shards()[1..] {
                let (this, mover, shard) = (self.clone(), mover.clone(), shard.clone());
                let name = format!("common tables of {}", shard.shard_id());
                loops.spawn(repeat(
                    name,
                    QUICK_ROUND,
                    stop.clone(),
                    COPY_PAUSE,
                    move || {
                        let (this, mover, shard) = (this.clone(), mover.clone(), shard.clone());
                        async move { this.copy_common_tables(&mover, &shard).await }
                    },
                ));
            }
            let (this, mover) = (self.clone(), mover.clone());
            let name = "moves".to_string();
            loops.spawn(repeat(
                name,
                LONG_ROUND,
                stop.clone(),
                ORDER_PAUSE,
                move || {
                    let (this, mover) = (this.clone(), mover.clone());
                    async move { this.move_universes(&mover).await }
                },
            ));
        }
        let this = self.clone();
        let name = "migrations".to_string();
        loops.spawn(repeat(
            name,
            LONG_ROUND,
            stop.clone(),
            ORDER_PAUSE,
            move || {
                let this = this.clone();
                async move { this.run_migrations().await }
            },
        ));
        let this = self.clone();
        let name = "registry".to_string();
        loops.spawn(repeat(
            name,
            REGISTRY_ROUND,
            stop.clone(),
            MESSAGE_PAUSE,
            move || {
                let this = this.clone();
                async move { this.look_after_registry().await }
            },
        ));
        let mut stop = stop;
        let _ = stop.wait_for(|stopping| *stopping).await;
        // What was begun is safe to break off at any point.
        loops.shutdown().await;
    }

    fn note(&self, task: &str, result: Result<(), String>) {
        let mut problems = self.problems.lock().unwrap_or_else(PoisonError::into_inner);
        match result {
            Ok(()) => {
                if problems.remove(task).is_some() {
                    tracing::info!(service = SERVICE_NAME, task, "works again");
                }
            }
            Err(error) => {
                let known = problems.insert(task.to_string(), error.clone());
                if known.as_ref() != Some(&error) {
                    tracing::error!(service = SERVICE_NAME, task, %error, "does not work");
                }
            }
        }
    }

    async fn announce(&self, event_type: &str, payload: &Value) {
        let Some(url) = &self.settings.realtime_url else {
            return;
        };
        let event = platform_events::build_event(event_type, payload);
        if let Err(error) = platform_events::publish_http(url, "ops.sharding", &event).await {
            tracing::warn!(service = SERVICE_NAME, event_type, %error, "event not published");
        }
    }

    // ----- Measuring -------------------------------------------------------

    async fn measure(&self, shard: &Shard) {
        let shard_id = shard.shard_id();
        let measuring = async {
            let answered = self
                .shards
                .measure_shard(shard, &self.steps)
                .await
                .map_err(|error| format!("the directory has no record: {error}"))?;
            *self
                .last_directory_answer
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Instant::now();
            if !answered {
                return Err("the shard does not answer".to_string());
            }
            self.shards
                .directory()
                .upsert_shard_server(ShardServerUpsert {
                    server_id: shard_id.to_string(),
                    server_type: "game".to_string(),
                    region: self.settings.region.clone(),
                    endpoint: self.settings.endpoint.clone(),
                    status: "online".to_string(),
                    current_load: self.players_of(shard_id).await?,
                    max_capacity: self.settings.capacity,
                    health_score: 1.0,
                })
                .await
                .map(drop)
        };
        let result = tokio::time::timeout(MEASURE_LIMIT, measuring)
            .await
            .unwrap_or_else(|_| Err("no answer in time".to_string()));
        self.note(&format!("measure {shard_id}"), result);
    }

    async fn players_of(&self, shard_id: &str) -> Result<i64, String> {
        let overview = self
            .shards
            .shard_overview()
            .await
            .map_err(|error| error.to_string())?;
        Ok(overview
            .iter()
            .find(|shard| shard.shard_id == shard_id)
            .and_then(|shard| shard.report["players"].as_i64())
            .unwrap_or(0))
    }

    // ----- What all shards have in common ----------------------------------

    async fn copy_common_tables(&self, mover: &UniverseMover, shard: &Shard) {
        let shard_id = shard.shard_id();
        let copying = async {
            match mover.copy_common_tables(shard_id).await {
                Ok(0) => Ok(()),
                Ok(rows) => {
                    tracing::info!(
                        service = SERVICE_NAME,
                        shard_id,
                        rows,
                        "common tables copied"
                    );
                    Ok(())
                }
                Err(error) => Err(error.to_string()),
            }
        };
        let result = tokio::time::timeout(COPY_LIMIT, copying)
            .await
            .unwrap_or_else(|_| Err("no answer in time".to_string()));
        self.note(&format!("common tables of {shard_id}"), result);
    }

    // ----- Moves -----------------------------------------------------------

    async fn move_universes(&self, mover: &UniverseMover) {
        match work::run("moves", mover.work()).await {
            Ok(None) => self.note("moves", Ok(())),
            Ok(Some(ended)) => {
                self.note("moves", Ok(()));
                self.report_move(&ended).await;
            }
            Err(error) => self.note("moves", Err(error.to_string())),
        }
    }

    /// What Prometheus is told about the move under way, and about migrations that
    /// failed. Nothing while the directory does not answer.
    pub async fn figures(&self) -> Vec<Figure> {
        let figure = |name, help, labels, value| Figure {
            name,
            help,
            labels,
            value,
        };
        let mut figures = Vec::new();
        if let Ok(moves) = self.shards.universe_moves().await {
            let open = moves.iter().find(|job| job.finished_at_unix.is_none());
            figures.push(figure(
                "universus_shard_moves_open",
                "Universes that are moving to another shard",
                Vec::new(),
                f64::from(u8::from(open.is_some())),
            ));
            if let Some(job) = open {
                let phase = || vec![("phase", job.phase.as_str().to_string())];
                figures.push(figure(
                    "universus_shard_move_phase_seconds",
                    "Time since the move under way entered its phase",
                    phase(),
                    job.phase_seconds,
                ));
                figures.push(figure(
                    "universus_shard_move_failures",
                    "Attempts in a row at this phase of the move that failed",
                    phase(),
                    f64::from(job.failures),
                ));
            }
        }
        for shard in self.shards.shards() {
            let shard_id = shard.shard_id();
            if let Ok(runs) = self.shards.shard_migration_runs(shard_id).await {
                let failed = runs.first().is_some_and(|run| run.state == "failed");
                figures.push(figure(
                    "universus_shard_migration_failed",
                    "Whether the last migration that staff asked for failed",
                    vec![("shard", shard_id.to_string())],
                    f64::from(u8::from(failed)),
                ));
            }
        }
        figures
    }

    async fn report_move(&self, ended: &ShardMove) {
        tracing::info!(
            service = SERVICE_NAME,
            move_id = ended.id,
            universe_id = ended.universe_id,
            source = ended.source_shard_id,
            target = ended.target_shard_id,
            phase = ended.phase.as_str(),
            rows = ended.rows_total,
            maintenance_seconds = ended.maintenance_seconds,
            "a move has ended"
        );
        let event_type = if ended.phase == ShardMovePhase::Done {
            "shard.universe_moved"
        } else {
            "shard.move_cancelled"
        };
        self.announce(
            event_type,
            &json!({
                "moveId": ended.id,
                "universeId": ended.universe_id,
                "sourceShardId": ended.source_shard_id,
                "targetShardId": ended.target_shard_id,
                "rows": ended.rows_total,
                "error": ended.last_error,
            }),
        )
        .await;
    }

    // ----- Migrations ------------------------------------------------------

    async fn run_migrations(&self) {
        let result = work::run("migrations", self.next_migration()).await;
        self.note("migrations", result);
    }

    async fn next_migration(&self) -> Result<(), String> {
        let directory = self.shards.directory();
        let Some(lease) = directory
            .acquire_lease(MIGRATION_LEASE, &self.worker_id, MIGRATION_LEASE_TIME)
            .await?
        else {
            return Ok(());
        };
        let worked = async {
            while let Some(run) = self
                .shards
                .start_shard_migration(&lease)
                .await
                .map_err(|error| error.to_string())?
            {
                self.migrate(&lease, &run).await?;
            }
            Ok(())
        };
        let renewal = async {
            loop {
                tokio::time::sleep(MIGRATION_LEASE_TIME / 4).await;
                if let Ok(false) = directory.renew_lease(&lease, MIGRATION_LEASE_TIME).await {
                    return;
                }
            }
        };
        let result = tokio::select! {
            result = worked => result,
            () = renewal => Err("another process runs the migrations now".to_string()),
        };
        directory.release_lease(&lease).await?;
        result
    }

    async fn migrate(&self, lease: &Lease, run: &ShardMigrationRun) -> Result<(), String> {
        let shard_id = &run.shard_id;
        tracing::info!(
            service = SERVICE_NAME,
            run_id = run.id,
            shard_id,
            "migrating a shard"
        );
        let failure = self.migration_script(shard_id).await.err();
        let last_applied = self.last_applied(shard_id).await;
        if let Some(error) = &failure {
            tracing::error!(
                service = SERVICE_NAME,
                run_id = run.id,
                shard_id,
                error,
                "the migrations of a shard failed"
            );
        }
        self.shards
            .finish_shard_migration(lease, run.id, last_applied.as_deref(), failure.as_deref())
            .await
            .map_err(|error| error.to_string())?;
        if let Some(shard) = self.shards.shard(shard_id) {
            self.measure(shard).await;
        }
        self.announce(
            if failure.is_some() {
                "shard.migrations_failed"
            } else {
                "shard.migrations_applied"
            },
            &json!({"shardId": shard_id, "runId": run.id, "lastApplied": last_applied}),
        )
        .await;
        Ok(())
    }

    /// The error is for staff. The script has taken the password out.
    async fn migration_script(&self, shard_id: &str) -> Result<(), String> {
        let mover = self
            .mover
            .as_ref()
            .ok_or("SHARD_OWNER_DATABASES is not set, so nobody may change the tables")?;
        let variables = mover
            .owner_environment(shard_id)
            .map_err(|error| error.to_string())?;
        let output = tokio::process::Command::new(&self.settings.migration_command[0])
            .args(&self.settings.migration_command[1..])
            .envs(variables.iter().map(|(name, value)| (*name, value)))
            .env("MIGRATION_SQL_DIR", &self.settings.migration_steps)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|error| format!("the migration script cannot run: {error}"))?;
        if output.status.success() {
            return Ok(());
        }
        let printed = [output.stdout, output.stderr].concat();
        let printed = String::from_utf8_lossy(&printed);
        let printed = printed.trim();
        let skipped = printed.chars().count().saturating_sub(ERROR_CHARACTERS);
        Err(printed.chars().skip(skipped).collect())
    }

    async fn last_applied(&self, shard_id: &str) -> Option<String> {
        let shard = self.shards.shard(shard_id)?;
        shard.database().last_applied_migration().await.ok()?
    }

    // ----- The registry of servers -----------------------------------------

    async fn look_after_registry(&self) {
        let result = async {
            let directory = self.shards.directory();
            let expired = directory
                .expire_stale_shard_servers(self.settings.stale_after_seconds)
                .await?;
            if expired > 0 {
                tracing::warn!(service = SERVICE_NAME, expired, "servers are silent");
            }
            for shard in self.shards.shards() {
                self.refuse_messages(shard.shard_id()).await?;
            }
            Ok(())
        };
        let result = result.await;
        self.note("registry", result);
    }

    /// Nothing in the game sends messages between servers, and none of their
    /// kinds has a meaning here. Whoever queues one learns that it was not done.
    async fn refuse_messages(&self, server_id: &str) -> Result<(), String> {
        let directory = self.shards.directory();
        for message in directory
            .claim_cross_server_messages(server_id, &self.worker_id, 32, MESSAGE_LEASE_SECONDS)
            .await?
        {
            let reason = format!(
                "no service handles messages of type {}",
                message.message_type
            );
            directory
                .fail_cross_server_message(message.id, &self.worker_id, &reason, 1, 1)
                .await?;
            tracing::warn!(
                service = SERVICE_NAME,
                message_id = message.id,
                reason,
                "refused"
            );
        }
        Ok(())
    }

    // ----- Health ----------------------------------------------------------

    fn report(&self) -> (bool, Value) {
        let silence = self
            .last_directory_answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed();
        let problems = self
            .problems
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        // A restart brings no stopped shard back, but may help with a directory
        // that this process alone cannot reach.
        let ready = silence < LONGEST_SILENCE;
        let status = match (ready, problems.is_empty()) {
            (false, _) => "unavailable",
            (true, false) => "degraded",
            (true, true) => "ok",
        };
        let report = json!({
            "status": status,
            "service": SERVICE_NAME,
            "secondsSinceDirectoryAnswer": silence.as_secs(),
            "problems": problems.keys().collect::<Vec<_>>(),
        });
        (ready, report)
    }
}

/// Again and again until `stop`. A round that panics is logged, and the next one
/// follows.
async fn repeat<F, Round>(
    name: String,
    longest_round: Duration,
    mut stop: watch::Receiver<bool>,
    pause: Duration,
    round: F,
) where
    F: Fn() -> Round,
    Round: Future<Output = ()> + Send + 'static,
{
    while !*stop.borrow() {
        beat(&name, longest_round);
        let mut running = JoinSet::new();
        running.spawn(round());
        if let Some(Err(error)) = running.join_next().await {
            tracing::error!(service = SERVICE_NAME, %error, "a round ended in a panic");
        }
        let _ = tokio::time::timeout(pause, stop.wait_for(|stopping| *stopping)).await;
    }
}

pub fn status_router(keeper: Arc<ShardKeeper>) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/ready", get(ready))
        .with_state(keeper)
}

async fn ready(State(keeper): State<Arc<ShardKeeper>>) -> (StatusCode, Json<Value>) {
    let (ready, report) = keeper.report();
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(report))
}
