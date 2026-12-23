//! A task that panics, hangs or never starts takes nothing else with it (RT-2).

use std::sync::Arc;
use std::time::{Duration, Instant};

use platform_consensus::LeaseCoordinator;
use platform_tenancy::{TenantAccessLevel, TenantContext};
use platform_worker_runtime::{JobStatus, RetryPolicy, WorkerRuntime};

fn context() -> TenantContext {
    TenantContext {
        tenant_id: "tenant".to_string(),
        tenant_name: None,
        access_level: TenantAccessLevel::Worker,
    }
}

async fn finished(runtime: &WorkerRuntime, job_id: u64) -> (JobStatus, String) {
    for _ in 0..200 {
        let record = runtime.job_record(job_id).await.expect("known job");
        if record.status != JobStatus::Running && runtime.stats().await.total_inflight == 0 {
            return (record.status, record.error_message.unwrap_or_default());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the job keeps its place: {:?}", runtime.stats().await);
}

#[tokio::test]
async fn a_panic_gives_the_place_back() {
    let runtime = WorkerRuntime::current(1);
    for _ in 0..3 {
        let job = runtime
            .spawn_tenant_task(context(), async { panic!("broken job") })
            .expect("the place is free again");
        let (status, error) = finished(&runtime, job).await;
        assert_eq!(status, JobStatus::Failed);
        assert!(error.contains("broken job"), "{error}");
    }
    let stats = runtime.stats().await;
    assert_eq!((stats.total_failed, stats.per_tenant["tenant"]), (3, 0));
}

#[tokio::test]
async fn a_task_that_hangs_is_stopped() {
    let runtime = WorkerRuntime::current(1).with_time_limit(Duration::from_millis(50));
    let job = runtime
        .spawn_tenant_task(context(), std::future::pending())
        .unwrap();
    let (status, error) = finished(&runtime, job).await;
    assert_eq!(status, JobStatus::Failed);
    assert!(error.contains("stopped after"), "{error}");
}

#[tokio::test]
async fn a_panic_is_tried_again_like_any_failure() {
    let runtime = WorkerRuntime::current(1);
    let job = runtime
        .spawn_with_retry(
            context(),
            "panics",
            RetryPolicy::fixed(2, Duration::from_millis(1)),
            || async { panic!("always") },
        )
        .unwrap();
    assert_eq!(finished(&runtime, job).await.0, JobStatus::DeadLettered);
}

#[tokio::test]
async fn a_lease_that_is_taken_costs_no_place_and_a_panic_frees_it() {
    let runtime = WorkerRuntime::current(1);
    let leases = Arc::new(LeaseCoordinator::new());
    let minute = Duration::from_secs(60);
    let held = leases.acquire("job", "somebody", minute).await.unwrap();
    for _ in 0..2 {
        runtime
            .spawn_leased_tenant_task(
                context(),
                Arc::clone(&leases),
                "job".to_string(),
                minute,
                async { Ok(()) },
            )
            .await
            .expect_err("somebody else has the lease");
    }
    assert_eq!(runtime.stats().await.total_inflight, 0);
    leases.release(&held.resource, &held.owner).await;
    let job = runtime
        .spawn_leased_tenant_task(
            context(),
            Arc::clone(&leases),
            "job".to_string(),
            minute,
            async { panic!("with the lease") },
        )
        .await
        .unwrap();
    finished(&runtime, job).await;
    leases
        .acquire("job", "next", minute)
        .await
        .expect("the lease is free");
}

#[tokio::test]
async fn shutdown_does_not_wait_longer_than_it_was_told() {
    let runtime = WorkerRuntime::current(1);
    runtime
        .spawn_tenant_task(context(), std::future::pending())
        .unwrap();
    let start = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(5),
        runtime.shutdown(Duration::from_millis(50)),
    )
    .await
    .expect("shutdown ends");
    assert!(start.elapsed() >= Duration::from_millis(50));
}

#[tokio::test]
async fn finished_jobs_are_forgotten_in_the_end() {
    let runtime = WorkerRuntime::current(4_000);
    for _ in 0..3_000 {
        runtime
            .spawn_tenant_task(context(), async { Ok(()) })
            .unwrap();
    }
    runtime.shutdown(Duration::from_secs(30)).await;
    assert_eq!(runtime.stats().await.total_completed, 3_000);
    assert_eq!(runtime.all_jobs().await.len(), 1_000);
}
