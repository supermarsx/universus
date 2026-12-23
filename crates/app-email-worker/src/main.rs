//! The email service. Without `EMAIL_PROVIDER_URL` it runs, sends nothing and
//! reports that email is off.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use adapter_provider_email::EmailProvider;
use app_email_worker::EmailCarrier;
use axum::routing::get;
use axum::Router;
use platform_auth::AuthConfig;
use platform_db::{process_instance, CommunicationEvidenceKey, ShardRouter};
use platform_messages::{
    dispatchers, number, run_dispatchers, setting, token_authority, Carrier, Dispatcher,
    DispatcherSettings, Health,
};

const SERVICE_NAME: &str = "app-email-worker";

#[tokio::main]
async fn main() {
    platform_observability::init(SERVICE_NAME);
    if let Err(error) = run().await {
        tracing::error!(service = SERVICE_NAME, error, "email service cannot run");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let lease_seconds = number("EMAIL_WORKER_LEASE_SECONDS", 90, 5..=900)?;
    let timeout = EmailProvider::timeout_from_env().map_err(|error| error.to_string())?;
    if lease_seconds < timeout.as_secs() as i64 + 5 {
        return Err(
            "EMAIL_WORKER_LEASE_SECONDS must exceed EMAIL_PROVIDER_TIMEOUT_SECONDS by 5".into(),
        );
    }
    let universe_ids = setting("EMAIL_WORKER_UNIVERSE_ID")
        .map(|id| {
            id.parse::<i64>()
                .ok()
                .filter(|id| *id > 0)
                .map(|id| vec![id])
        })
        .map(|ids| ids.ok_or("EMAIL_WORKER_UNIVERSE_ID must be a universe id or empty"))
        .transpose()?;
    let settings = DispatcherSettings {
        universe_ids: universe_ids.clone(),
        worker_id: process_instance(
            &setting("EMAIL_WORKER_ID").unwrap_or_else(|| "email-worker".into()),
        ),
        concurrency: number("EMAIL_WORKER_CLAIM_LIMIT", 8, 1..=100)? as usize,
        lease_seconds,
        poll_interval: Duration::from_millis(
            number("EMAIL_WORKER_POLL_MILLIS", 1_000, 50..=60_000)? as u64,
        ),
        retry_base_seconds: number("EMAIL_WORKER_RETRY_BASE_SECONDS", 15, 1..=3_600)?,
    };
    let staleness = number("EMAIL_READINESS_MAX_STALENESS_SECONDS", 30, 1..=3_600)? as u64;
    let port = number("EMAIL_WORKER_HEALTH_PORT", 3002, 1..=65_535)? as u16;
    let token_file = setting("COMMUNICATION_SERVICE_TOKEN_FILE")
        .map(PathBuf::from)
        .ok_or("COMMUNICATION_SERVICE_TOKEN_FILE is required")?;
    AuthConfig::from_env()
        .validate_runtime()
        .map_err(|_| "the authentication configuration is invalid")?;
    let evidence_key = CommunicationEvidenceKey::from_env()
        .map_err(|_| "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 is invalid")?;
    let shards = ShardRouter::from_environment()?;
    shards.announce(SERVICE_NAME);

    let carrier = EmailCarrier::from_env();
    match &carrier {
        Ok(carrier) => tracing::info!(
            service = SERVICE_NAME,
            provider = carrier.provider_key(),
            port,
            "email service started"
        ),
        Err(reason) => tracing::warn!(
            service = SERVICE_NAME,
            reason,
            port,
            "email is off; messages stay in the outbox until they expire"
        ),
    }
    let dispatchers = dispatchers(&shards, |shard| {
        Dispatcher::new(
            shard.database().clone(),
            carrier.clone().map(|carrier| EmailCarrier {
                shard_id: shard.shard_id().to_string(),
                ..carrier
            }),
            token_authority(token_file.clone(), universe_ids.clone()),
            evidence_key.clone(),
            settings.clone(),
        )
    });
    let mut stop = platform_messages::shutdown_signal();
    shards.monitor().start()?;
    let sending = {
        let (shards, dispatchers, stop) = (shards.clone(), Arc::clone(&dispatchers), stop.clone());
        tokio::spawn(async move { run_dispatchers(&shards, &dispatchers, stop).await })
    };
    let health = Router::new().route(
        "/health",
        get(move || {
            let (shards, dispatchers) = (shards.clone(), Arc::clone(&dispatchers));
            async move { Health::check(SERVICE_NAME, &shards, &dispatchers, staleness).await }
        }),
    );
    axum::Server::try_bind(&SocketAddr::from(([0, 0, 0, 0], port)))
        .map_err(|error| format!("port {port}: {error}"))?
        .serve(health.into_make_service())
        .with_graceful_shutdown(async move {
            let _ = stop.wait_for(|stopping| *stopping).await;
        })
        .await
        .map_err(|error| error.to_string())?;
    sending.await.map_err(|error| error.to_string())
}
