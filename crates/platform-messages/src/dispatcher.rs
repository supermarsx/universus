use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use platform_db::{
    AttemptStart, CommunicationActor, CommunicationChannel, CommunicationClaim, CommunicationError,
    CommunicationEvidenceKey, CommunicationJob, Database, Delivery, DeliveryContent,
    DeliveryDecision, DeliveryReport, ReportedReceiver,
};
use platform_observability::metrics::{Counter, Gauge};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

/// Slots that only security messages may use, so that a provider that is slow
/// with everything else does not hold up a password reset.
const RESERVED: usize = 2;
const UPKEEP_INTERVAL: Duration = Duration::from_secs(20);
/// The loop goes round once a minute at the latest, see `poll_interval`.
const LOOP_LIMIT: Duration = Duration::from_secs(180);

static HANDLED: Counter = Counter::new(
    "universus_messages_handled_total",
    "Messages of the outbox that were taken up, by what became of them",
    &["channel", "outcome"],
);
static CHANNEL_READY: Gauge = Gauge::new(
    "universus_message_channel_ready",
    "1 if messages are sent, 0 if the provider or the service token fails. Absent \
     while the channel is off",
    &["channel"],
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// The provider did not take the message. Trying later may help.
    Retry,
    /// The connection broke off after the message was handed over.
    Unknown,
    /// Trying again cannot help.
    Permanent,
    /// The address does not exist.
    BadAddress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendFailure {
    pub code: &'static str,
    pub kind: FailureKind,
}

/// A provider and the way to write for it.
pub trait Carrier: Send + Sync + 'static {
    type Message: Send;
    const CHANNEL: CommunicationChannel;

    fn provider_key(&self) -> &str;

    fn reset_tokens(&self) -> Option<&platform_auth::ActionTokenKey> {
        None
    }

    /// Whether a message with an unknown result is sent again.
    fn repeat_unknown(&self) -> bool;

    /// The message, and for an SMS the number of parts to be paid.
    fn write(
        &self,
        job: &CommunicationJob,
        delivery: &Delivery,
    ) -> Result<(Self::Message, Option<i32>), &'static str>;

    /// Returns the provider's id of the message.
    fn send(
        &self,
        message: Self::Message,
    ) -> impl Future<Output = Result<String, SendFailure>> + Send;
}

/// Reads the service token again for every message, so that a token that was
/// taken away or ran out stops the service.
pub type Authority = dyn Fn() -> Result<CommunicationActor, &'static str> + Send + Sync;

#[derive(Debug, Clone)]
pub struct DispatcherSettings {
    /// `None` means every universe of the database.
    pub universe_ids: Option<Vec<i64>>,
    pub worker_id: String,
    /// Messages on their way at the same time.
    pub concurrency: usize,
    pub lease_seconds: i64,
    pub poll_interval: Duration,
    pub retry_base_seconds: i64,
}

/// What the health page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelReport {
    pub state: &'static str,
    pub reason: Option<&'static str>,
    pub last_database_success: Instant,
}

pub struct Dispatcher<C> {
    database: Database,
    carrier: Result<C, &'static str>,
    authority: Box<Authority>,
    evidence_key: CommunicationEvidenceKey,
    settings: DispatcherSettings,
    report: Mutex<ChannelReport>,
}

/// 15 s, 30 s, 60 s and so on up to an hour, spread by up to a fifth so that
/// messages that failed together do not come back together.
pub fn retry_delay_seconds(base: i64, attempts: i32, job_id: i64) -> i64 {
    let doublings = u32::try_from(attempts.saturating_sub(1).clamp(0, 12)).unwrap_or(0);
    let delay = base.saturating_mul(1 << doublings).clamp(1, 3_600);
    delay + job_id.rem_euclid(delay / 5 + 1)
}

impl<C: Carrier> Dispatcher<C> {
    /// `carrier` is the reason code if the channel is not configured. The
    /// service then runs, sends nothing and says so.
    pub fn new(
        database: Database,
        carrier: Result<C, &'static str>,
        authority: Box<Authority>,
        evidence_key: CommunicationEvidenceKey,
        settings: DispatcherSettings,
    ) -> Arc<Self> {
        let report = ChannelReport {
            state: if carrier.is_ok() { "ready" } else { "off" },
            reason: carrier.as_ref().err().copied(),
            last_database_success: Instant::now(),
        };
        Arc::new(Self {
            database,
            carrier,
            authority,
            evidence_key,
            settings,
            report: Mutex::new(report),
        })
    }

    pub fn report(&self) -> ChannelReport {
        self.report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn note(&self, change: impl FnOnce(&mut ChannelReport)) {
        change(
            &mut self
                .report
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }

    fn provider_key(&self) -> Option<&str> {
        self.carrier.as_ref().ok().map(C::provider_key)
    }

    /// Runs until `shutdown` becomes true and the messages on their way are
    /// done.
    pub async fn run(self: Arc<Self>, mut shutdown: watch::Receiver<bool>) {
        let slots = Arc::new(Semaphore::new(self.settings.concurrency.max(RESERVED + 1)));
        let mut sending = JoinSet::new();
        let mut last_upkeep: Option<Instant> = None;
        while !*shutdown.borrow() {
            platform_observability::work::beat("dispatch", LOOP_LIMIT);
            while sending.try_join_next().is_some() {}
            if last_upkeep.is_none_or(|last| last.elapsed() >= UPKEEP_INTERVAL) {
                self.upkeep().await;
                last_upkeep = Some(Instant::now());
            }
            let started = self.claim(&slots, &mut sending).await;
            if started > 0 {
                // There may be more; go on as soon as a slot is free.
                tokio::select! {
                    _ = sending.join_next() => continue,
                    _ = shutdown.changed() => break,
                    () = tokio::time::sleep(self.settings.poll_interval) => continue,
                }
            }
            tokio::select! {
                _ = shutdown.changed() => break,
                () = tokio::time::sleep(self.settings.poll_interval) => {}
            }
        }
        while sending.join_next().await.is_some() {}
    }

    /// Sends everything that is due now and returns how many messages it took.
    pub async fn run_once(self: &Arc<Self>) -> usize {
        let slots = Arc::new(Semaphore::new(self.settings.concurrency.max(RESERVED + 1)));
        let mut total = 0;
        loop {
            let mut sending = JoinSet::new();
            let started = self.claim(&slots, &mut sending).await;
            while sending.join_next().await.is_some() {}
            total += started;
            if started == 0 {
                return total;
            }
        }
    }

    /// Reports the state of the channel and ends messages that came too late.
    pub async fn upkeep(&self) {
        if let (Ok(actor), Some(tokens)) = (
            (self.authority)(),
            self.carrier.as_ref().ok().and_then(Carrier::reset_tokens),
        ) {
            if self
                .database
                .dispatch_staff_resets(&actor, tokens, &self.evidence_key)
                .await
                .is_err()
            {
                tracing::warn!("staff reset queue unavailable");
            }
        }
        let expired = match (self.authority)() {
            Ok(actor) => self
                .database
                .expire_communications(C::CHANNEL, &actor, &self.evidence_key)
                .await
                .map_err(|_| "database_unavailable"),
            Err(reason) => Err(reason),
        };
        match expired {
            Ok(0) => {}
            Ok(count) => tracing::warn!(
                channel = C::CHANNEL.as_str(),
                count,
                "messages expired before they were sent"
            ),
            // A service limited to some universes leaves this to the others.
            Err(_) => tracing::debug!(channel = C::CHANNEL.as_str(), "no upkeep"),
        }
        self.publish_state(false).await;
    }

    async fn publish_state(&self, sent: bool) {
        let ChannelReport { state, reason, .. } = self.report();
        if state != "off" {
            let is_ready = f64::from(u8::from(state == "ready"));
            CHANNEL_READY.set(&[C::CHANNEL.as_str()], is_ready);
        }
        let saved = self
            .database
            .report_channel_status(C::CHANNEL, state, reason, self.provider_key(), sent)
            .await;
        match saved {
            Ok(()) => self.note(|report| report.last_database_success = Instant::now()),
            Err(_) => tracing::error!(
                channel = C::CHANNEL.as_str(),
                "the state of the channel could not be saved"
            ),
        }
    }

    async fn set_state(&self, state: &'static str, reason: Option<&'static str>, sent: bool) {
        let mut changed = false;
        self.note(|report| {
            changed = report.state != state || report.reason != reason;
            report.state = state;
            report.reason = reason;
        });
        if changed || sent {
            self.publish_state(sent).await;
        }
    }

    async fn claim(self: &Arc<Self>, slots: &Arc<Semaphore>, sending: &mut JoinSet<()>) -> usize {
        let Ok(carrier) = &self.carrier else {
            return 0;
        };
        let free = slots.available_permits();
        if free == 0 {
            return 0;
        }
        let actor = match (self.authority)() {
            Ok(actor) => actor,
            Err(reason) => {
                tracing::error!(
                    channel = C::CHANNEL.as_str(),
                    reason,
                    "no authority to send"
                );
                self.set_state("failing", Some("service_token_invalid"), false)
                    .await;
                return 0;
            }
        };
        let security_only = free <= RESERVED;
        let limit = if security_only { free } else { free - RESERVED };
        let claimed = self
            .database
            .claim_due_communications(
                &CommunicationClaim {
                    universe_ids: self.settings.universe_ids.clone(),
                    channel: C::CHANNEL,
                    worker_id: &self.settings.worker_id,
                    limit: i64::try_from(limit).unwrap_or(1),
                    lease_seconds: self.settings.lease_seconds,
                    security_only,
                    repeat_unknown: carrier.repeat_unknown(),
                },
                &actor,
                &self.evidence_key,
            )
            .await;
        let jobs = match claimed {
            Ok(jobs) => {
                self.note(|report| {
                    report.last_database_success = Instant::now();
                    if report.reason == Some("service_token_invalid") {
                        report.state = "ready";
                        report.reason = None;
                    }
                });
                jobs
            }
            Err(error) => {
                tracing::error!(channel = C::CHANNEL.as_str(), %error, "messages could not be claimed");
                return 0;
            }
        };
        let count = jobs.len();
        for job in jobs {
            let Ok(slot) = Arc::clone(slots).try_acquire_owned() else {
                break; // The lease runs out and costs no attempt.
            };
            let this = Arc::clone(self);
            sending.spawn(async move { this.handle(job, slot).await });
        }
        count
    }

    async fn handle(&self, job: CommunicationJob, _slot: OwnedSemaphorePermit) {
        let (job_id, attempt) = (job.id, job.attempts);
        let channel = C::CHANNEL.as_str();
        // Every outcome is a name in the code.
        let result = self.deliver(job).await;
        HANDLED.add(
            &[channel, result.as_ref().map_or("error", |outcome| outcome)],
            1,
        );
        match result {
            Ok(outcome) => tracing::info!(channel, job_id, attempt, outcome, "message handled"),
            // The lease runs out and the message is taken up again.
            Err(error) => {
                tracing::error!(channel, job_id, attempt, %error, "message left for later")
            }
        }
    }

    fn actor(&self) -> Result<CommunicationActor, CommunicationError> {
        (self.authority)().map_err(|_| CommunicationError::Unauthorized)
    }

    async fn deliver(&self, job: CommunicationJob) -> Result<&'static str, CommunicationError> {
        let Ok(carrier) = &self.carrier else {
            return Ok("off");
        };
        let actor = self.actor()?;
        let key = &self.evidence_key;
        let worker_id = self.settings.worker_id.as_str();
        let suppress = |reason: &'static str| {
            let (job, actor) = (&job, &actor);
            async move {
                self.database
                    .suppress_communication(job, worker_id, reason, actor, key)
                    .await
                    .map(|_| reason)
            }
        };
        let delivery = match self.database.prepare_delivery(&job, &actor, key).await? {
            DeliveryDecision::Send(delivery) => delivery,
            DeliveryDecision::Suppress(reason) => return suppress(reason).await,
            DeliveryDecision::Wait { seconds, reason } => {
                self.database
                    .defer_communication(&job, reason, seconds, &actor, key)
                    .await?;
                return Ok(reason);
            }
        };
        let (message, parts) = match carrier.write(&job, &delivery) {
            Ok(written) => written,
            Err(reason) => {
                self.database
                    .give_up_communication(&job, carrier.provider_key(), reason, &actor, key)
                    .await?;
                return Ok(reason);
            }
        };
        let summary_of = match &delivery.content {
            DeliveryContent::Summary { notice_type, .. } => Some(notice_type.as_str()),
            _ => None,
        };
        let job = match self
            .database
            .begin_communication_attempt(
                &job,
                self.settings.lease_seconds,
                summary_of,
                parts,
                &actor,
                key,
            )
            .await?
        {
            AttemptStart::Started(job) => job,
            AttemptStart::TooExpensive(reason) => return suppress(reason).await,
        };

        match carrier.send(message).await {
            Ok(message_id) => {
                self.note_sent(&job, carrier.provider_key(), &message_id, &delivery)
                    .await?;
                self.set_state("ready", None, true).await;
                Ok("sent")
            }
            Err(failure) => self.note_failure(&job, carrier, failure, &delivery).await,
        }
    }

    /// The provider has the message. If this cannot be noted, it may be sent
    /// twice, so it is tried for a while.
    async fn note_sent(
        &self,
        job: &CommunicationJob,
        provider_key: &str,
        message_id: &str,
        delivery: &Delivery,
    ) -> Result<(), CommunicationError> {
        let mut tries = 0;
        loop {
            let noted = match self.actor() {
                Ok(actor) => self
                    .database
                    .mark_communication_sent(
                        job,
                        &self.settings.worker_id,
                        provider_key,
                        message_id,
                        delivery.destination_hmac,
                        &delivery.destination_masked,
                        &actor,
                        &self.evidence_key,
                    )
                    .await
                    .map(|_| ()),
                Err(error) => Err(error),
            };
            tries += 1;
            match noted {
                Err(CommunicationError::Database | CommunicationError::Unauthorized)
                    if tries < 5 =>
                {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                result => return result,
            }
        }
    }

    async fn note_failure(
        &self,
        job: &CommunicationJob,
        carrier: &C,
        failure: SendFailure,
        delivery: &Delivery,
    ) -> Result<&'static str, CommunicationError> {
        let actor = self.actor()?;
        let key = &self.evidence_key;
        let provider_key = carrier.provider_key();
        let code = failure.code;
        if failure.kind != FailureKind::Unknown && C::CHANNEL == CommunicationChannel::Sms {
            self.database.release_sms_cost(job).await?;
        }
        let retry = match failure.kind {
            FailureKind::Retry => true,
            FailureKind::Unknown => carrier.repeat_unknown(),
            FailureKind::Permanent | FailureKind::BadAddress => false,
        };
        if retry {
            let delay = retry_delay_seconds(self.settings.retry_base_seconds, job.attempts, job.id);
            self.database
                .fail_communication_attempt(
                    job,
                    &self.settings.worker_id,
                    provider_key,
                    code,
                    delay,
                    &actor,
                    key,
                )
                .await?;
        } else {
            self.database
                .give_up_communication(job, provider_key, code, &actor, key)
                .await?;
        }
        if failure.kind == FailureKind::BadAddress {
            self.database
                .record_delivery_report(
                    C::CHANNEL,
                    DeliveryReport::Bounce,
                    ReportedReceiver::Address(&delivery.destination),
                    key,
                )
                .await?;
        } else {
            self.set_state("failing", Some(code), false).await;
        }
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_double_and_end_at_an_hour() {
        let exact = |attempts| retry_delay_seconds(15, attempts, 0);
        assert_eq!([exact(1), exact(2), exact(4)], [15, 30, 120]);
        assert_eq!(exact(20), 3_600);
        for job_id in 0..50 {
            assert!((15..=18).contains(&retry_delay_seconds(15, 1, job_id)));
        }
    }
}
