//! Shared runtime helper for workers that need tenant-safe threading, instrumentation,
//! graceful shutdown, job lifecycle tracking, retry policies, and dead letter queue.
//!
//! Features:
//! - Spawn tenant-scoped tasks with instrumentation
//! - Spawn leased tasks (consensus-backed exclusivity)
//! - Configurable retry policies (fixed, exponential backoff)
//! - Dead letter queue for failed tasks
//! - Job lifecycle tracking (pending → running → completed/failed)
//! - Graceful shutdown with configurable timeout
//! - Per-tenant and aggregate statistics

use anyhow::Result;
use platform_consensus::LeaseCoordinator;
use platform_tenancy::TenantContext;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use thiserror::Error;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::time::Duration;
use tracing::{span, Instrument, Level};

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Errors returned by the worker runtime when scheduling tasks.
#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("worker runtime is shutting down")]
    ShuttingDown,

    #[error("maximum in-flight tasks exceeded")]
    MaxInflight,

    #[error("failed to acquire lease: {0}")]
    LeaseAcquire(String),
}

// ---------------------------------------------------------------------------
// Retry policy
// ---------------------------------------------------------------------------

/// Configurable retry policy for failed tasks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RetryPolicy {
    /// No retries; fail immediately.
    None,
    /// Retry up to `max_attempts` times with a fixed delay between attempts.
    Fixed { max_attempts: u32, delay: Duration },
    /// Retry up to `max_attempts` times with exponential backoff.
    ExponentialBackoff {
        max_attempts: u32,
        initial_delay: Duration,
        max_delay: Duration,
        multiplier: f64,
    },
}

impl RetryPolicy {
    pub fn fixed(max_attempts: u32, delay: Duration) -> Self {
        Self::Fixed {
            max_attempts,
            delay,
        }
    }

    pub fn exponential(max_attempts: u32, initial_delay: Duration, max_delay: Duration) -> Self {
        Self::ExponentialBackoff {
            max_attempts,
            initial_delay,
            max_delay,
            multiplier: 2.0,
        }
    }

    /// Compute the delay for a given attempt (0-indexed).
    pub fn delay_for_attempt(&self, attempt: u32) -> Option<Duration> {
        match self {
            RetryPolicy::None => None,
            RetryPolicy::Fixed {
                max_attempts,
                delay,
            } => {
                if attempt < *max_attempts {
                    Some(*delay)
                } else {
                    None
                }
            }
            RetryPolicy::ExponentialBackoff {
                max_attempts,
                initial_delay,
                max_delay,
                multiplier,
            } => {
                if attempt < *max_attempts {
                    let delay_ms =
                        initial_delay.as_millis() as f64 * multiplier.powi(attempt as i32);
                    let capped =
                        Duration::from_millis(delay_ms.min(max_delay.as_millis() as f64) as u64);
                    Some(capped)
                } else {
                    None
                }
            }
        }
    }

    /// Maximum number of attempts (including the first).
    pub fn max_attempts(&self) -> u32 {
        match self {
            RetryPolicy::None => 1,
            RetryPolicy::Fixed { max_attempts, .. } => *max_attempts,
            RetryPolicy::ExponentialBackoff { max_attempts, .. } => *max_attempts,
        }
    }
}

// ---------------------------------------------------------------------------
// Job lifecycle
// ---------------------------------------------------------------------------

/// Status of a tracked job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobStatus {
    Pending,
    Running,
    Completed,
    Failed,
    DeadLettered,
}

/// A tracked job entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub job_id: u64,
    pub tenant_id: String,
    pub description: String,
    pub status: JobStatus,
    pub attempt: u32,
    pub max_attempts: u32,
    pub error_message: Option<String>,
}

/// Dead letter entry for permanently failed tasks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeadLetterEntry {
    pub job_id: u64,
    pub tenant_id: String,
    pub description: String,
    pub error_message: String,
    pub attempts: u32,
}

// ---------------------------------------------------------------------------
// WorkerStats
// ---------------------------------------------------------------------------

/// Describes basic runtime snapshot data.
#[derive(Debug, Clone)]
pub struct WorkerStats {
    pub total_inflight: usize,
    pub per_tenant: HashMap<String, usize>,
    pub total_completed: u64,
    pub total_failed: u64,
    pub dead_letter_count: usize,
}

// ---------------------------------------------------------------------------
// WorkerRuntime
// ---------------------------------------------------------------------------

/// Finished jobs that can still be looked up, and tasks that failed for good.
const REMEMBERED: usize = 1_000;
/// A task without an end would keep its place for ever.
pub const DEFAULT_TIME_LIMIT: Duration = Duration::from_secs(15 * 60);

/// Tenant-aware worker runtime that tracks concurrency, instrumentation, and graceful shutdown.
///
/// A task that panics or takes too long fails like any other: it gives its place
/// back, and the worker goes on.
pub struct WorkerRuntime {
    handle: Handle,
    max_inflight: usize,
    time_limit: Duration,
    shutting_down: AtomicBool,
    next_job_id: AtomicU64,
    state: Arc<RuntimeState>,
}

#[derive(Default)]
struct RuntimeState {
    inflight: AtomicUsize,
    idle: Notify,
    completed: AtomicU64,
    failed: AtomicU64,
    books: Mutex<Books>,
}

#[derive(Default)]
struct Books {
    tenants: HashMap<String, usize>,
    jobs: HashMap<u64, JobRecord>,
    /// Oldest first, to forget them in this order.
    finished: VecDeque<u64>,
    dead_letters: VecDeque<DeadLetterEntry>,
}

impl RuntimeState {
    fn books(&self) -> MutexGuard<'_, Books> {
        self.books.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, job_id: u64, change: impl FnOnce(&mut JobRecord)) {
        if let Some(record) = self.books().jobs.get_mut(&job_id) {
            change(record);
        }
    }

    fn finish(&self, job_id: u64, status: JobStatus) {
        match status {
            JobStatus::Completed => &self.completed,
            _ => &self.failed,
        }
        .fetch_add(1, Ordering::SeqCst);
        let mut books = self.books();
        if let Some(record) = books.jobs.get_mut(&job_id) {
            record.status = status;
        }
        books.finished.push_back(job_id);
        while books.finished.len() > REMEMBERED {
            if let Some(oldest) = books.finished.pop_front() {
                books.jobs.remove(&oldest);
            }
        }
    }
}

/// A place among the running tasks, given back whatever happens to the task.
struct Place {
    state: Arc<RuntimeState>,
    tenant_id: Option<String>,
}

impl Place {
    fn count_for(&mut self, tenant_id: &str) {
        *self
            .state
            .books()
            .tenants
            .entry(tenant_id.to_string())
            .or_insert(0) += 1;
        self.tenant_id = Some(tenant_id.to_string());
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(tenant_id) = &self.tenant_id {
            let mut books = self.state.books();
            if let Some(count) = books.tenants.get_mut(tenant_id) {
                *count = count.saturating_sub(1);
            }
        }
        if self.state.inflight.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.state.idle.notify_waiters();
        }
    }
}

/// Ends the task with the future that waits for it.
struct Running(tokio::task::JoinHandle<Result<()>>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn guarded<F>(time_limit: Duration, work: F) -> Result<()>
where
    F: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let mut running = Running(tokio::spawn(work.in_current_span()));
    match tokio::time::timeout(time_limit, &mut running.0).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) if error.is_panic() => {
            let cause = error.into_panic();
            let message = cause
                .downcast_ref::<&str>()
                .map(ToString::to_string)
                .or_else(|| cause.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            Err(anyhow::anyhow!("the task panicked: {message}"))
        }
        Ok(Err(error)) => Err(error.into()),
        Err(_) => Err(anyhow::anyhow!(
            "the task was stopped after {} seconds",
            time_limit.as_secs_f64()
        )),
    }
}

impl WorkerRuntime {
    pub fn from_handle(handle: Handle, max_inflight: usize) -> Self {
        Self {
            handle,
            max_inflight,
            time_limit: DEFAULT_TIME_LIMIT,
            shutting_down: AtomicBool::new(false),
            next_job_id: AtomicU64::new(1),
            state: Arc::default(),
        }
    }

    pub fn current(max_inflight: usize) -> Self {
        Self::from_handle(Handle::current(), max_inflight)
    }

    /// How long one attempt of a task may take.
    pub fn with_time_limit(self, time_limit: Duration) -> Self {
        Self { time_limit, ..self }
    }

    fn take_place(&self) -> Result<Place, RuntimeError> {
        if self.shutting_down.load(Ordering::SeqCst) {
            return Err(RuntimeError::ShuttingDown);
        }
        self.state
            .inflight
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
                (current < self.max_inflight).then_some(current + 1)
            })
            .map_err(|_| RuntimeError::MaxInflight)?;
        Ok(Place {
            state: Arc::clone(&self.state),
            tenant_id: None,
        })
    }

    fn register(
        &self,
        place: &mut Place,
        context: &TenantContext,
        description: String,
        max_attempts: u32,
    ) -> u64 {
        let job_id = self.next_job_id.fetch_add(1, Ordering::SeqCst);
        place.count_for(&context.tenant_id);
        self.state.books().jobs.insert(
            job_id,
            JobRecord {
                job_id,
                tenant_id: context.tenant_id.clone(),
                description,
                status: JobStatus::Running,
                attempt: 1,
                max_attempts,
                error_message: None,
            },
        );
        job_id
    }

    /// Spawn a tenant-aware task. The provided future runs with instrumentation and leak counters.
    pub fn spawn_tenant_task<F>(&self, context: TenantContext, work: F) -> Result<u64, RuntimeError>
    where
        F: std::future::Future<Output = Result<()>> + Send + 'static,
    {
        let mut place = self.take_place()?;
        let job_id = self.register(&mut place, &context, String::new(), 1);
        self.start(place, job_id, &context.tenant_id, work, async {});
        Ok(job_id)
    }

    /// Spawn a tenant-aware task that first acquires a consensus lease and releases it on completion.
    pub async fn spawn_leased_tenant_task<F>(
        &self,
        context: TenantContext,
        coordinator: Arc<LeaseCoordinator>,
        resource: String,
        ttl: Duration,
        work: F,
    ) -> Result<u64, RuntimeError>
    where
        F: std::future::Future<Output = Result<()>> + Send + 'static,
    {
        let mut place = self.take_place()?;
        let lease = coordinator
            .acquire(&resource, &context.tenant_id, ttl)
            .await
            .map_err(|error| RuntimeError::LeaseAcquire(error.to_string()))?;
        let job_id = self.register(&mut place, &context, format!("leased:{resource}"), 1);
        self.start(place, job_id, &context.tenant_id, work, async move {
            coordinator.release(&lease.resource, &lease.owner).await;
        });
        Ok(job_id)
    }

    fn start<F, After>(
        &self,
        place: Place,
        job_id: u64,
        tenant_id: &str,
        work: F,
        afterwards: After,
    ) where
        F: std::future::Future<Output = Result<()>> + Send + 'static,
        After: std::future::Future<Output = ()> + Send + 'static,
    {
        let span = span!(Level::INFO, "worker_task", tenant = %tenant_id, job_id = %job_id);
        let time_limit = self.time_limit;
        let task = async move {
            tracing::debug!("task started");
            let result = guarded(time_limit, work).await;
            afterwards.await;
            match result {
                Ok(()) => place.state.finish(job_id, JobStatus::Completed),
                Err(error) => {
                    tracing::error!(%error, "worker task reported error");
                    place.state.update(job_id, |record| {
                        record.error_message = Some(error.to_string());
                    });
                    place.state.finish(job_id, JobStatus::Failed);
                }
            }
            drop(place);
        };
        self.handle.spawn(task.instrument(span));
    }

    /// Spawn a task with a retry policy. On permanent failure, the job is dead-lettered.
    pub fn spawn_with_retry<F, Fac>(
        &self,
        context: TenantContext,
        description: &str,
        policy: RetryPolicy,
        factory: Fac,
    ) -> Result<u64, RuntimeError>
    where
        Fac: Fn() -> F + Send + Sync + 'static,
        F: std::future::Future<Output = Result<()>> + Send + 'static,
    {
        let mut place = self.take_place()?;
        let description = description.to_string();
        let job_id = self.register(
            &mut place,
            &context,
            description.clone(),
            policy.max_attempts(),
        );
        let tenant_id = context.tenant_id;
        let span = span!(
            Level::INFO,
            "worker_task_retry",
            tenant = %tenant_id,
            job_id = %job_id,
            description = %description
        );
        let time_limit = self.time_limit;
        let task = async move {
            let state = Arc::clone(&place.state);
            let mut attempt = 0_u32;
            loop {
                attempt += 1;
                let Err(error) = guarded(time_limit, factory()).await else {
                    state.update(job_id, |record| record.attempt = attempt);
                    state.finish(job_id, JobStatus::Completed);
                    break;
                };
                state.update(job_id, |record| {
                    record.attempt = attempt;
                    record.error_message = Some(error.to_string());
                });
                if let Some(delay) = policy.delay_for_attempt(attempt) {
                    tracing::warn!(attempt, %error, "retrying after delay");
                    tokio::time::sleep(delay).await;
                    continue;
                }
                tracing::error!(attempt, %error, "task exhausted retries, dead-lettered");
                state.finish(job_id, JobStatus::DeadLettered);
                let mut books = state.books();
                books.dead_letters.push_back(DeadLetterEntry {
                    job_id,
                    tenant_id,
                    description,
                    error_message: error.to_string(),
                    attempts: attempt,
                });
                if books.dead_letters.len() > REMEMBERED {
                    books.dead_letters.pop_front();
                }
                break;
            }
            drop(place);
        };
        self.handle.spawn(task.instrument(span));
        Ok(job_id)
    }

    /// Returns a snapshot of runtime statistics.
    pub async fn stats(&self) -> WorkerStats {
        let books = self.state.books();
        WorkerStats {
            total_inflight: self.state.inflight.load(Ordering::SeqCst),
            per_tenant: books.tenants.clone(),
            total_completed: self.state.completed.load(Ordering::SeqCst),
            total_failed: self.state.failed.load(Ordering::SeqCst),
            dead_letter_count: books.dead_letters.len(),
        }
    }

    /// Get the record for a specific job. Only the latest finished ones are kept.
    pub async fn job_record(&self, job_id: u64) -> Option<JobRecord> {
        self.state.books().jobs.get(&job_id).cloned()
    }

    /// List all job records.
    pub async fn all_jobs(&self) -> Vec<JobRecord> {
        self.state.books().jobs.values().cloned().collect()
    }

    /// Get all dead letter entries.
    pub async fn dead_letter_queue(&self) -> Vec<DeadLetterEntry> {
        self.state.books().dead_letters.iter().cloned().collect()
    }

    /// Clear dead letter queue.
    pub async fn clear_dead_letters(&self) {
        self.state.books().dead_letters.clear();
    }

    /// Takes a dead-lettered job out of the queue, for whoever submits it again.
    pub async fn replay_dead_letter(&self, dead_letter_job_id: u64) -> Option<DeadLetterEntry> {
        let mut books = self.state.books();
        let index = books
            .dead_letters
            .iter()
            .position(|entry| entry.job_id == dead_letter_job_id)?;
        books.dead_letters.remove(index)
    }

    /// Check if the runtime is shutting down.
    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
    }

    /// Gracefully stop the runtime by waiting for all tasks to finish, but not
    /// longer than `timeout`.
    pub async fn shutdown(&self, timeout: Duration) {
        self.shutting_down.store(true, Ordering::SeqCst);
        let all_done = async {
            loop {
                let idle = self.state.idle.notified();
                tokio::pin!(idle);
                idle.as_mut().enable();
                if self.state.inflight.load(Ordering::SeqCst) == 0 {
                    return;
                }
                idle.await;
            }
        };
        let _ = tokio::time::timeout(timeout, all_done).await;
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use platform_tenancy::TenantAccessLevel;
    use tokio::sync::Mutex;
    use tokio::time::Duration;

    fn ctx(id: &str) -> TenantContext {
        TenantContext {
            tenant_id: id.to_string(),
            tenant_name: Some("T".into()),
            access_level: TenantAccessLevel::Worker,
        }
    }

    #[tokio::test]
    async fn spawn_tasks_and_collect_stats() {
        let runtime = WorkerRuntime::current(2);
        let notify = Arc::new(Notify::new());
        let inner = notify.clone();
        runtime
            .spawn_tenant_task(ctx("tenant-x"), async move {
                inner.notify_waiters();
                Ok(())
            })
            .unwrap();
        notify.notified().await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        let stats = runtime.stats().await;
        assert!(stats.total_inflight <= 2);
    }

    #[tokio::test]
    async fn shutdown_waits_for_tasks() {
        let runtime = WorkerRuntime::current(1);
        runtime
            .spawn_tenant_task(ctx("tenant-y"), async move {
                tokio::time::sleep(Duration::from_millis(10)).await;
                Ok(())
            })
            .unwrap();
        runtime.shutdown(Duration::from_secs(1)).await;
        let stats = runtime.stats().await;
        assert_eq!(stats.total_inflight, 0);
    }

    #[tokio::test]
    async fn max_inflight_enforced() {
        let runtime = WorkerRuntime::current(1);
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let tx = Arc::new(Mutex::new(Some(tx)));
        let tx_clone = tx.clone();
        // Occupy the single slot.
        runtime
            .spawn_tenant_task(ctx("t"), async move {
                let mut guard = tx_clone.lock().await;
                if let Some(tx) = guard.take() {
                    let _ = tx.send(());
                }
                tokio::time::sleep(Duration::from_secs(10)).await;
                Ok(())
            })
            .unwrap();
        rx.await.unwrap(); // Ensure the first task is running.
        let err = runtime.spawn_tenant_task(ctx("t"), async { Ok(()) });
        assert!(matches!(err, Err(RuntimeError::MaxInflight)));
    }

    #[tokio::test]
    async fn shutting_down_rejects_new_tasks() {
        let runtime = WorkerRuntime::current(10);
        runtime.shutdown(Duration::from_millis(1)).await;
        assert!(runtime.is_shutting_down());
        let err = runtime.spawn_tenant_task(ctx("t"), async { Ok(()) });
        assert!(matches!(err, Err(RuntimeError::ShuttingDown)));
    }

    #[tokio::test]
    async fn job_returns_id() {
        let runtime = WorkerRuntime::current(10);
        let id = runtime
            .spawn_tenant_task(ctx("t"), async { Ok(()) })
            .unwrap();
        assert!(id > 0);
    }

    #[tokio::test]
    async fn completed_task_updates_stats() {
        let runtime = WorkerRuntime::current(10);
        let notify = Arc::new(Notify::new());
        let inner = notify.clone();
        runtime
            .spawn_tenant_task(ctx("t"), async move {
                inner.notify_waiters();
                Ok(())
            })
            .unwrap();
        notify.notified().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let stats = runtime.stats().await;
        assert_eq!(stats.total_completed, 1);
        assert_eq!(stats.total_failed, 0);
    }

    #[tokio::test]
    async fn failed_task_updates_stats() {
        let runtime = WorkerRuntime::current(10);
        let notify = Arc::new(Notify::new());
        let inner = notify.clone();
        runtime
            .spawn_tenant_task(ctx("t"), async move {
                inner.notify_waiters();
                anyhow::bail!("intentional failure")
            })
            .unwrap();
        notify.notified().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let stats = runtime.stats().await;
        assert_eq!(stats.total_failed, 1);
    }

    // ---- Retry policy tests ----

    #[test]
    fn retry_none_has_no_delay() {
        let policy = RetryPolicy::None;
        assert_eq!(policy.max_attempts(), 1);
        assert_eq!(policy.delay_for_attempt(0), None);
    }

    #[test]
    fn retry_fixed_delay() {
        let policy = RetryPolicy::fixed(3, Duration::from_millis(100));
        assert_eq!(policy.max_attempts(), 3);
        assert_eq!(
            policy.delay_for_attempt(0),
            Some(Duration::from_millis(100))
        );
        assert_eq!(
            policy.delay_for_attempt(1),
            Some(Duration::from_millis(100))
        );
        assert_eq!(
            policy.delay_for_attempt(2),
            Some(Duration::from_millis(100))
        );
        assert_eq!(policy.delay_for_attempt(3), None);
    }

    #[test]
    fn retry_exponential_backoff() {
        let policy =
            RetryPolicy::exponential(4, Duration::from_millis(100), Duration::from_secs(5));
        assert_eq!(policy.max_attempts(), 4);
        // attempt 0: 100ms
        assert_eq!(
            policy.delay_for_attempt(0),
            Some(Duration::from_millis(100))
        );
        // attempt 1: 200ms
        assert_eq!(
            policy.delay_for_attempt(1),
            Some(Duration::from_millis(200))
        );
        // attempt 2: 400ms
        assert_eq!(
            policy.delay_for_attempt(2),
            Some(Duration::from_millis(400))
        );
        // attempt 3: 800ms
        assert_eq!(
            policy.delay_for_attempt(3),
            Some(Duration::from_millis(800))
        );
        // attempt 4: exhausted
        assert_eq!(policy.delay_for_attempt(4), None);
    }

    #[test]
    fn retry_exponential_capped() {
        let policy =
            RetryPolicy::exponential(10, Duration::from_millis(500), Duration::from_secs(2));
        // attempt 3: 500 * 2^3 = 4000ms, but cap is 2000ms
        assert_eq!(policy.delay_for_attempt(3), Some(Duration::from_secs(2)));
    }

    // ---- spawn_with_retry tests ----

    #[tokio::test]
    async fn retry_succeeds_on_first_attempt() {
        let runtime = WorkerRuntime::current(10);
        let notify = Arc::new(Notify::new());
        let inner = notify.clone();
        let _job_id = runtime
            .spawn_with_retry(
                ctx("t"),
                "test-ok",
                RetryPolicy::fixed(3, Duration::from_millis(10)),
                move || {
                    let inner = inner.clone();
                    async move {
                        inner.notify_waiters();
                        Ok(())
                    }
                },
            )
            .unwrap();
        notify.notified().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let stats = runtime.stats().await;
        assert_eq!(stats.total_completed, 1);
        assert_eq!(stats.dead_letter_count, 0);
    }

    #[tokio::test]
    async fn retry_exhausts_and_dead_letters() {
        let runtime = WorkerRuntime::current(10);
        let counter = Arc::new(AtomicU64::new(0));
        let counter_clone = counter.clone();
        let _job_id = runtime
            .spawn_with_retry(
                ctx("t"),
                "always-fail",
                RetryPolicy::fixed(2, Duration::from_millis(10)),
                move || {
                    let counter_clone = counter_clone.clone();
                    async move {
                        counter_clone.fetch_add(1, Ordering::SeqCst);
                        anyhow::bail!("permanent error")
                    }
                },
            )
            .unwrap();
        // Wait for retries to exhaust.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let stats = runtime.stats().await;
        assert_eq!(stats.dead_letter_count, 1);
        assert_eq!(stats.total_failed, 1);

        let dl = runtime.dead_letter_queue().await;
        assert_eq!(dl.len(), 1);
        assert_eq!(dl[0].tenant_id, "t");
        assert!(dl[0].error_message.contains("permanent error"));
    }

    #[tokio::test]
    async fn retry_succeeds_after_failures() {
        let runtime = WorkerRuntime::current(10);
        let counter = Arc::new(AtomicU64::new(0));
        let counter_clone = counter.clone();
        let _job_id = runtime
            .spawn_with_retry(
                ctx("t"),
                "eventual-ok",
                RetryPolicy::fixed(5, Duration::from_millis(10)),
                move || {
                    let counter_clone = counter_clone.clone();
                    async move {
                        let attempt = counter_clone.fetch_add(1, Ordering::SeqCst);
                        if attempt < 2 {
                            anyhow::bail!("transient error")
                        }
                        Ok(())
                    }
                },
            )
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let stats = runtime.stats().await;
        assert_eq!(stats.total_completed, 1);
        assert_eq!(stats.dead_letter_count, 0);
        assert_eq!(counter.load(Ordering::SeqCst), 3);
    }

    // ---- Dead letter management tests ----

    #[tokio::test]
    async fn clear_dead_letters() {
        let runtime = WorkerRuntime::current(10);
        runtime
            .spawn_with_retry(ctx("t"), "fail", RetryPolicy::None, || async {
                anyhow::bail!("nope")
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(runtime.dead_letter_queue().await.len(), 1);
        runtime.clear_dead_letters().await;
        assert_eq!(runtime.dead_letter_queue().await.len(), 0);
    }

    #[tokio::test]
    async fn replay_dead_letter_removes_entry() {
        let runtime = WorkerRuntime::current(10);
        let _id = runtime
            .spawn_with_retry(ctx("t"), "fail", RetryPolicy::None, || async {
                anyhow::bail!("nope")
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let dl = runtime.dead_letter_queue().await;
        assert_eq!(dl.len(), 1);
        let replayed = runtime.replay_dead_letter(dl[0].job_id).await;
        assert!(replayed.is_some());
        assert_eq!(runtime.dead_letter_queue().await.len(), 0);
    }

    // ---- Job record tests ----

    #[tokio::test]
    async fn job_record_tracked() {
        let runtime = WorkerRuntime::current(10);
        let notify = Arc::new(Notify::new());
        let inner = notify.clone();
        let id = runtime
            .spawn_tenant_task(ctx("t"), async move {
                inner.notify_waiters();
                Ok(())
            })
            .unwrap();
        notify.notified().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let record = runtime.job_record(id).await;
        assert!(record.is_some());
        let record = record.unwrap();
        assert_eq!(record.status, JobStatus::Completed);
    }

    #[tokio::test]
    async fn all_jobs_lists_all() {
        let runtime = WorkerRuntime::current(10);
        let done = Arc::new(AtomicU64::new(0));
        let d1 = done.clone();
        let d2 = done.clone();
        runtime
            .spawn_tenant_task(ctx("a"), async move {
                d1.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        runtime
            .spawn_tenant_task(ctx("b"), async move {
                d2.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        // Wait for both tasks to complete.
        for _ in 0..100 {
            if done.load(Ordering::SeqCst) >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let jobs = runtime.all_jobs().await;
        assert_eq!(jobs.len(), 2);
    }

    // ---- JobStatus / RetryPolicy serde ----

    #[test]
    fn job_status_serialization() {
        let status = JobStatus::DeadLettered;
        let json = serde_json::to_string(&status).unwrap();
        let parsed: JobStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, JobStatus::DeadLettered);
    }

    #[test]
    fn retry_policy_serialization() {
        let policy =
            RetryPolicy::exponential(3, Duration::from_millis(100), Duration::from_secs(5));
        let json = serde_json::to_string(&policy).unwrap();
        let parsed: RetryPolicy = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.max_attempts(), 3);
    }
}
