//! Writes the text messages of the outbox and hands them to the SMS provider.

use std::sync::Arc;

use adapter_provider_sms::{Failure, HttpSmsProvider, SmsDispatch};
use platform_auth::ActionTokenKey;
use platform_db::{CommunicationChannel, CommunicationJob, Delivery};
use platform_messages::{
    sms_parts, write_sms, Carrier, FailureKind, SendFailure, LOCAL_PHONE_CODE_KEY,
    PHONE_CODE_KEY_ENV,
};

#[derive(Clone)]
pub struct SmsCarrier {
    pub provider: Arc<HttpSmsProvider>,
    pub code_key: ActionTokenKey,
}

pub struct Outgoing {
    job_id: i64,
    idempotency_key: String,
    destination: String,
    text: String,
}

impl SmsCarrier {
    /// The error is the reason that the operator sees.
    pub fn from_env() -> Result<Self, &'static str> {
        let provider = HttpSmsProvider::from_env()
            .map_err(|error| {
                tracing::error!(%error, "SMS is off");
                "provider_configuration_invalid"
            })?
            .ok_or("provider_not_configured")?;
        let code_key = platform_messages::secret(PHONE_CODE_KEY_ENV, LOCAL_PHONE_CODE_KEY)
            .and_then(|key| ActionTokenKey::new(key.as_bytes().to_vec()).ok())
            .ok_or("phone_code_key_invalid")?;
        Ok(Self {
            provider: Arc::new(provider),
            code_key,
        })
    }
}

impl Carrier for SmsCarrier {
    type Message = Outgoing;
    const CHANNEL: CommunicationChannel = CommunicationChannel::Sms;

    fn provider_key(&self) -> &str {
        self.provider.provider_key()
    }

    /// Every SMS costs money, so one that may have been sent is repeated only
    /// if the provider recognises it.
    fn repeat_unknown(&self) -> bool {
        self.provider.recognises_repeats()
    }

    fn write(
        &self,
        job: &CommunicationJob,
        delivery: &Delivery,
    ) -> Result<(Outgoing, Option<i32>), &'static str> {
        let text = write_sms(delivery, &self.code_key).map_err(|reason| reason.0)?;
        let parts = sms_parts(&text);
        let outgoing = Outgoing {
            job_id: job.id,
            idempotency_key: job.idempotency_key.clone(),
            destination: delivery.destination.to_string(),
            text,
        };
        Ok((outgoing, Some(parts)))
    }

    async fn send(&self, message: Outgoing) -> Result<String, SendFailure> {
        let provider = Arc::clone(&self.provider);
        tokio::task::spawn_blocking(move || {
            provider.dispatch(SmsDispatch {
                job_id: message.job_id,
                destination: &message.destination,
                text: &message.text,
                idempotency_key: &message.idempotency_key,
            })
        })
        .await
        .map_err(|_| SendFailure {
            code: "provider_task_failed",
            kind: FailureKind::Unknown,
        })?
        .map(|sent| sent.provider_message_id)
        .map_err(|error| SendFailure {
            code: error.reason_code(),
            kind: match error.failure() {
                Failure::Retry => FailureKind::Retry,
                Failure::Unknown => FailureKind::Unknown,
                Failure::Permanent => FailureKind::Permanent,
            },
        })
    }
}
