//! Payments: notices that wait, refunds to send, orders whose notice may be
//! lost, the daily comparison with the gateways, and gifts nobody accepted.

use std::sync::OnceLock;
use std::time::Duration;

use adapter_provider_payments::{environment_setting, Gateways};

use super::{Job, JobContext, JobFuture, ProcessedTask};

pub const JOB: Job = Job {
    task_type: "scheduler.payments",
    interval_env: "PAYMENTS_INTERVAL_SECS",
    default_interval_seconds: 60,
    run: Some(run),
};

fn gateways() -> &'static Gateways {
    static GATEWAYS: OnceLock<Gateways> = OnceLock::new();
    GATEWAYS.get_or_init(|| {
        Gateways::from_settings(environment_setting, &platform_auth::runtime_environment())
    })
}

fn run(context: JobContext<'_>) -> JobFuture<'_> {
    Box::pin(async move {
        // Leaves time for the last request to a gateway. Should the lease end
        // nevertheless, another worker takes other rows.
        let time = Duration::from_secs(context.lease_seconds.max(0) as u64 / 2);
        let done = context
            .database
            .run_payment_work(gateways(), time)
            .await
            .map_err(|error| format!("payments failed: {error}"))?;
        Ok(ProcessedTask::new(serde_json::json!({
            "kind": "payments_tick",
            "notices": done.notices,
            "refunds": done.refunds,
            "orders": done.orders,
            "compared": done.compared,
            "completed": done.completed,
            "giftsReturned": done.gifts_returned,
            "failures": done.failures,
            "scheduled": context.payload,
        })))
    })
}
