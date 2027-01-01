//! Bot processing worker.
//!
//! Calls the bot API's `process-all` endpoint on a schedule change or safety
//! tick. While bots still wait and turns progress it calls again at once.
//!
//! Configuration via environment variables:
//! - `BOT_WORKER_INTERVAL_MS` — interval between processing cycles in ms (default: 60000)
//! - `BOT_WORKER_MAX_INFLIGHT` — max concurrent tasks (default: 8)
//! - `BOT_API_URL` — base URL for the bot API (default: "http://localhost:4001")
//! - `BOT_WORKER_SERVICE_TOKEN` — externally provisioned `bot.process` service credential
//! - `BOT_WORKER_TENANT_ID` — tenant ID for worker context
//! - `BOT_WORKER_TENANT_NAME` — tenant display name
//! - `BOT_HTTP_TIMEOUT_SECS` — HTTP request timeout in seconds (default: 30)
//! - `REALTIME_GATEWAY_URL` — URL for publishing operational events

use std::env;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use platform_observability::http::{request_id, REQUEST_ID_HEADER};
use platform_observability::Monitor;
use platform_tenancy::{TenantAccessLevel, TenantContext};
use platform_worker_runtime::WorkerRuntime;
use reqwest::{Client, Url};
use serde_json::Value;
use tokio::sync::oneshot;
use tokio::time;

const SERVICE_NAME: &str = "app-bot-worker";
const DEFAULT_INTERVAL_MS: u64 = 60_000;
const DEFAULT_BOT_API_URL: &str = "http://localhost:4001";
const PROCESS_ALL_PATH: &str = "/api/admin/bots/process-all";
const WAIT: &str = "x-universus-bot-wait";

/// Cumulative counters for monitoring.
struct WorkerMetrics {
    cycles_total: AtomicU64,
    cycles_success: AtomicU64,
    cycles_failed: AtomicU64,
    total_bots_processed: AtomicU64,
}

impl WorkerMetrics {
    fn new() -> Self {
        Self {
            cycles_total: AtomicU64::new(0),
            cycles_success: AtomicU64::new(0),
            cycles_failed: AtomicU64::new(0),
            total_bots_processed: AtomicU64::new(0),
        }
    }

    fn record_success(&self, bots_processed: u64) {
        self.cycles_total.fetch_add(1, Ordering::Relaxed);
        self.cycles_success.fetch_add(1, Ordering::Relaxed);
        self.total_bots_processed
            .fetch_add(bots_processed, Ordering::Relaxed);
    }

    fn record_failure(&self) {
        self.cycles_total.fetch_add(1, Ordering::Relaxed);
        self.cycles_failed.fetch_add(1, Ordering::Relaxed);
    }

    fn snapshot(&self) -> MetricsSnapshot {
        MetricsSnapshot {
            cycles_total: self.cycles_total.load(Ordering::Relaxed),
            cycles_success: self.cycles_success.load(Ordering::Relaxed),
            cycles_failed: self.cycles_failed.load(Ordering::Relaxed),
            total_bots_processed: self.total_bots_processed.load(Ordering::Relaxed),
        }
    }
}

struct MetricsSnapshot {
    cycles_total: u64,
    cycles_success: u64,
    cycles_failed: u64,
    total_bots_processed: u64,
}

fn parse_interval_ms(raw: Option<&str>) -> u64 {
    raw.and_then(|value| value.parse::<u64>().ok())
        .filter(|milliseconds| *milliseconds > 0)
        .unwrap_or(DEFAULT_INTERVAL_MS)
}

fn parse_bot_api_url(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_BOT_API_URL)
        .to_string()
}

fn parse_env<T: std::str::FromStr>(key: &str, default: T) -> T {
    env::var(key)
        .ok()
        .and_then(|v| v.parse::<T>().ok())
        .unwrap_or(default)
}

fn build_process_all_url(base_url: &str) -> Result<Url, String> {
    let mut parsed = Url::parse(base_url)
        .map_err(|error| format!("invalid BOT_API_URL '{base_url}': {error}"))?;
    parsed.set_path(PROCESS_ALL_PATH);
    parsed.set_query(None);
    parsed.set_fragment(None);
    Ok(parsed)
}

fn extract_processed_count(payload: &Value) -> Option<u64> {
    fn count_from_value(value: &Value) -> Option<u64> {
        const CANDIDATE_KEYS: &[&str] = &[
            "processed",
            "processed_count",
            "processedCount",
            "count",
            "total_processed",
            "totalProcessed",
        ];

        CANDIDATE_KEYS
            .iter()
            .filter_map(|key| value.get(*key))
            .find_map(Value::as_u64)
    }

    count_from_value(payload).or_else(|| payload.get("data").and_then(count_from_value))
}

/// Bots that still wait for their turn, by the answer of the API.
fn extract_remaining_count(payload: &Value) -> u64 {
    let remaining = |value: &Value| value.get("remaining").and_then(Value::as_u64);
    remaining(payload)
        .or_else(|| payload.get("data").and_then(remaining))
        .unwrap_or(0)
}

struct ProcessCallOutcome {
    processed_count: Option<u64>,
    remaining: u64,
    message: Option<String>,
    supports_wait: bool,
}

impl ProcessCallOutcome {
    fn wait_after(&self, interval_ms: u64, timeout_secs: u64) -> Option<Duration> {
        if !self.supports_wait || interval_ms <= 1_000 || timeout_secs <= 15 {
            return None;
        }
        // Competing workers can see the same due turn. Back off after
        // an empty pass, including when another worker holds the bot.
        Some(if self.processed_count.unwrap_or(0) == 0 {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(250)
        })
    }
}

/// Only ask a supporting service to wait. Never store database credentials
/// here. A failed wait falls back to the existing periodic safety tick.
async fn wait_for_bots(client: &Client, endpoint: &Url, token: &str, cooldown: Duration) {
    time::sleep(cooldown).await;
    loop {
        let result = client
            .post(endpoint.clone())
            .bearer_auth(token)
            .header(WAIT, "1")
            .send()
            .await;
        match result {
            Ok(answer) if answer.status() == reqwest::StatusCode::OK => return,
            Ok(answer) if answer.status() == reqwest::StatusCode::NO_CONTENT => {
                // Bound reconnects even if an intermediary answers immediately.
                time::sleep(Duration::from_millis(250)).await;
            }
            _ => std::future::pending::<()>().await,
        }
    }
}

async fn call_process_all_bots(
    client: &Client,
    endpoint: &Url,
    service_token: &str,
) -> Result<ProcessCallOutcome, String> {
    if service_token.trim().is_empty() {
        return Err("BOT_WORKER_SERVICE_TOKEN is empty".to_string());
    }

    let mut request = client.post(endpoint.clone()).bearer_auth(service_token);
    if let Some(id) = request_id() {
        request = request.header(REQUEST_ID_HEADER, id);
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("request failed: {error}"))?;

    let status = response.status();
    let supports_wait = response
        .headers()
        .get(WAIT)
        .is_some_and(|value| value == "1");
    let payload = response.json::<Value>().await.ok();
    let message = payload.as_ref().and_then(|json| {
        json.get("message")
            .or_else(|| json.get("error"))
            .and_then(Value::as_str)
            .map(str::to_string)
    });

    if !status.is_success() {
        return Err(match message {
            Some(message) => format!("status {status}: {message}"),
            None => format!("status {status}"),
        });
    }

    if let Some(success) = payload
        .as_ref()
        .and_then(|json| json.get("success"))
        .and_then(Value::as_bool)
    {
        if !success {
            return Err(match message {
                Some(message) => format!("API reported failure: {message}"),
                None => "API reported failure".to_string(),
            });
        }
    }

    Ok(ProcessCallOutcome {
        supports_wait,
        processed_count: payload.as_ref().and_then(extract_processed_count),
        remaining: payload.as_ref().map_or(0, extract_remaining_count),
        message,
    })
}

fn tenant_context_from_env() -> TenantContext {
    let tenant_id = env::var("BOT_WORKER_TENANT_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "tenant-default".to_string());
    let tenant_name = env::var("BOT_WORKER_TENANT_NAME")
        .ok()
        .filter(|value| !value.trim().is_empty());

    TenantContext {
        tenant_id,
        tenant_name,
        access_level: TenantAccessLevel::Worker,
    }
}

async fn publish_ops_event(base_url: &str, event_type: &str, payload: &serde_json::Value) {
    let event = platform_events::build_event(event_type, payload);
    if let Err(error) = platform_events::publish_http(base_url, "ops.bot", &event).await {
        tracing::warn!(
            service = SERVICE_NAME,
            event_type,
            %error,
            "failed to publish ops event"
        );
    }
}

#[tokio::main]
async fn main() {
    platform_observability::init(SERVICE_NAME);

    let interval_ms = parse_interval_ms(env::var("BOT_WORKER_INTERVAL_MS").ok().as_deref());
    let max_inflight: usize = parse_env("BOT_WORKER_MAX_INFLIGHT", 8);
    let http_timeout_secs: u64 = parse_env("BOT_HTTP_TIMEOUT_SECS", 30);
    let bot_api_url = parse_bot_api_url(env::var("BOT_API_URL").ok().as_deref());
    let service_token = match env::var("BOT_WORKER_SERVICE_TOKEN")
        .ok()
        .filter(|token| !token.trim().is_empty())
    {
        Some(token) => token,
        None => {
            tracing::error!(
                service = SERVICE_NAME,
                "worker startup failed: BOT_WORKER_SERVICE_TOKEN is required"
            );
            return;
        }
    };
    let realtime_url: Option<String> = env::var("REALTIME_GATEWAY_URL")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let tenant_context = tenant_context_from_env();
    let runtime = WorkerRuntime::current(max_inflight);
    let metrics = Arc::new(WorkerMetrics::new());

    let endpoint = match build_process_all_url(&bot_api_url) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            tracing::error!(service = SERVICE_NAME, error = %error, "worker startup failed");
            return;
        }
    };
    let client = match Client::builder()
        .timeout(Duration::from_secs(http_timeout_secs))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::error!(
                service = SERVICE_NAME,
                error = %error,
                "failed to initialize HTTP client"
            );
            return;
        }
    };
    let mut ready_url = endpoint.clone();
    ready_url.set_path("/ready");
    let probe = client.clone();
    let monitor = Monitor::new().needs("bot-api", move || {
        let request = probe.get(ready_url.clone()).send();
        async move {
            let answer = request.await.and_then(|answer| answer.error_for_status());
            answer
                .map(|_| ())
                .map_err(|error| error.without_url().to_string())
        }
    });
    if let Err(error) = monitor.start() {
        tracing::error!(%error, "worker startup failed");
        return;
    }
    // Two missed cycles, and time for calls that take as long as they may.
    let stale_after =
        Duration::from_millis(interval_ms) * 2 + Duration::from_secs(http_timeout_secs * 2 + 60);
    let mut interval = time::interval(Duration::from_millis(interval_ms));
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut watch_after = None;

    tracing::info!(
        service = SERVICE_NAME,
        interval_ms,
        max_inflight,
        http_timeout_secs,
        tenant_id = %tenant_context.tenant_id,
        endpoint = %endpoint,
        has_realtime_url = realtime_url.is_some(),
        "worker startup"
    );

    let mut stop = platform_observability::stopping();
    let cycles = async {
        loop {
            tokio::select! {
                biased;
                _ = stop.wait_for(|stopping| *stopping) => break,
                _ = async {
                    if let Some(cooldown) = watch_after {
                        tokio::select! {
                            biased;
                            _ = interval.tick() => {}
                            _ = wait_for_bots(&client, &endpoint, &service_token, cooldown) => {
                                interval.reset();
                            }
                        }
                    } else {
                        interval.tick().await;
                    }
                } => {
                    watch_after = None;
                    let cycle = metrics.snapshot().cycles_total + 1;
                    tracing::info!(
                        service = SERVICE_NAME,
                        cycle,
                        endpoint = %endpoint,
                        "processing cycle started"
                    );

                    let client_ref = client.clone();
                    let endpoint_ref = endpoint.clone();
                    let service_token_ref = service_token.clone();
                    let context = tenant_context.clone();
                    let (done_tx, done_rx) = oneshot::channel::<Result<ProcessCallOutcome, String>>();
                    platform_observability::work::beat("bot_turns", stale_after);
                    let spawned = runtime.spawn_tenant_task(context, async move {
                        let call = call_process_all_bots(&client_ref, &endpoint_ref, &service_token_ref);
                        let result = platform_observability::work::run("bot_turns", call).await;
                        let _ = done_tx.send(result);
                        Ok(())
                    });
                    let cycle_result = match spawned {
                        Ok(_job_id) => match done_rx.await {
                            Ok(result) => result,
                            Err(_) => Err("bot runtime task ended before reporting result".to_string()),
                        },
                        Err(error) => Err(format!("failed to schedule bot cycle: {error}")),
                    };

                    match cycle_result {
                        Ok(outcome) => {
                            let bots = outcome.processed_count.unwrap_or(0);
                            metrics.record_success(bots);
                            // More are due than one call can play. A call that
                            // played nobody waits, or this would never rest.
                            if outcome.remaining > 0 && bots > 0 {
                                interval.reset_immediately();
                            } else {
                                watch_after = outcome.wait_after(interval_ms, http_timeout_secs);
                            }

                            tracing::info!(
                                service = SERVICE_NAME,
                                cycle,
                                processed_bots = bots,
                                remaining_bots = outcome.remaining,
                                // As `message` it would take the place of the text.
                                answer = outcome.message.as_deref(),
                                "processing cycle completed"
                            );

                            if let Some(url) = &realtime_url {
                                publish_ops_event(
                                    url,
                                    "bot.processing.completed",
                                    &serde_json::json!({
                                        "cycle": cycle,
                                        "botsProcessed": bots,
                                        "message": outcome.message
                                    }),
                                )
                                .await;
                            }
                        }
                        Err(error) => {
                            metrics.record_failure();

                            tracing::error!(
                                service = SERVICE_NAME,
                                cycle,
                                endpoint = %endpoint,
                                error = %error,
                                "processing cycle failed"
                            );

                            if let Some(url) = &realtime_url {
                                publish_ops_event(
                                    url,
                                    "bot.processing.failed",
                                    &serde_json::json!({
                                        "cycle": cycle,
                                        "error": error,
                                        "endpoint": endpoint.as_str()
                                    }),
                                )
                                .await;
                            }
                        }
                    }

                    // Log runtime stats after each cycle
                    let rt_stats = runtime.stats().await;
                    let snap = metrics.snapshot();
                    tracing::info!(
                        service = SERVICE_NAME,
                        cycles_total = snap.cycles_total,
                        cycles_success = snap.cycles_success,
                        cycles_failed = snap.cycles_failed,
                        total_bots_processed = snap.total_bots_processed,
                        runtime_inflight = rt_stats.total_inflight,
                        runtime_completed = rt_stats.total_completed,
                        "bot worker stats"
                    );
                }
            }
        }
    };
    // The bot API ends the turns it has begun by itself.
    platform_observability::finish_within(platform_observability::IN_HAND, cycles).await;

    let snap = metrics.snapshot();
    tracing::info!(
        service = SERVICE_NAME,
        cycles_total = snap.cycles_total,
        cycles_success = snap.cycles_success,
        cycles_failed = snap.cycles_failed,
        total_bots_processed = snap.total_bots_processed,
        "final metrics at shutdown"
    );

    tracing::info!(service = SERVICE_NAME, "worker shutdown complete");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_requires_support_and_backs_off_on_locked_turns() {
        let mut answer = ProcessCallOutcome {
            processed_count: Some(0),
            remaining: 1,
            message: None,
            supports_wait: false,
        };
        assert_eq!(answer.wait_after(60_000, 30), None);
        answer.supports_wait = true;
        assert_eq!(answer.wait_after(60_000, 15), None);
        assert_eq!(answer.wait_after(500, 30), None);
        assert_eq!(answer.wait_after(60_000, 30), Some(Duration::from_secs(2)));
        answer.processed_count = Some(3);
        answer.remaining = 0;
        assert_eq!(
            answer.wait_after(60_000, 30),
            Some(Duration::from_millis(250))
        );
    }

    #[test]
    fn parse_interval_uses_default_for_invalid_values() {
        assert_eq!(parse_interval_ms(None), DEFAULT_INTERVAL_MS);
        assert_eq!(parse_interval_ms(Some("0")), DEFAULT_INTERVAL_MS);
        assert_eq!(parse_interval_ms(Some("abc")), DEFAULT_INTERVAL_MS);
    }

    #[test]
    fn parse_interval_accepts_valid_values() {
        assert_eq!(parse_interval_ms(Some("5000")), 5000);
        assert_eq!(parse_interval_ms(Some("1")), 1);
        assert_eq!(parse_interval_ms(Some("120000")), 120000);
    }

    #[test]
    fn build_process_all_url_sets_expected_path() {
        let url = build_process_all_url("http://localhost:4001/base/path").unwrap();
        assert_eq!(
            url.as_str(),
            "http://localhost:4001/api/admin/bots/process-all"
        );
    }

    #[test]
    fn build_process_all_url_strips_query_and_fragment() {
        let url = build_process_all_url("http://example.com?foo=bar#baz").unwrap();
        assert_eq!(
            url.as_str(),
            "http://example.com/api/admin/bots/process-all"
        );
    }

    #[test]
    fn build_process_all_url_rejects_invalid_url() {
        let result = build_process_all_url("not-a-url");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("invalid BOT_API_URL"));
    }

    #[test]
    fn extract_processed_count_supports_common_shapes() {
        let top_level = serde_json::json!({ "processedCount": 17 });
        assert_eq!(extract_processed_count(&top_level), Some(17));

        let nested = serde_json::json!({ "data": { "processed": 9 } });
        assert_eq!(extract_processed_count(&nested), Some(9));

        let missing = serde_json::json!({ "success": true });
        assert_eq!(extract_processed_count(&missing), None);
    }

    #[test]
    fn extract_processed_count_all_key_variants() {
        for key in &[
            "processed",
            "processed_count",
            "processedCount",
            "count",
            "total_processed",
            "totalProcessed",
        ] {
            let json = serde_json::json!({ (*key): 42 });
            assert_eq!(
                extract_processed_count(&json),
                Some(42),
                "failed for key: {key}"
            );
        }
    }

    #[test]
    fn the_worker_knows_whether_bots_still_wait() {
        let answer = serde_json::json!({"success": true, "data": {"processed": 9, "remaining": 4}});
        assert_eq!(extract_remaining_count(&answer), 4);
        assert_eq!(extract_processed_count(&answer), Some(9));
        assert_eq!(extract_remaining_count(&serde_json::json!({})), 0);
    }

    #[test]
    fn parse_bot_api_url_defaults() {
        assert_eq!(parse_bot_api_url(None), DEFAULT_BOT_API_URL);
        assert_eq!(parse_bot_api_url(Some("")), DEFAULT_BOT_API_URL);
        assert_eq!(parse_bot_api_url(Some("  ")), DEFAULT_BOT_API_URL);
    }

    #[test]
    fn parse_bot_api_url_custom() {
        assert_eq!(
            parse_bot_api_url(Some("http://bots.local:9000")),
            "http://bots.local:9000"
        );
    }

    #[test]
    fn metrics_snapshot_tracking() {
        let m = WorkerMetrics::new();
        m.record_success(10);
        m.record_success(5);
        m.record_failure();

        let snap = m.snapshot();
        assert_eq!(snap.cycles_total, 3);
        assert_eq!(snap.cycles_success, 2);
        assert_eq!(snap.cycles_failed, 1);
        assert_eq!(snap.total_bots_processed, 15);
    }
}
