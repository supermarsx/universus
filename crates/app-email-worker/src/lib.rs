//! Writes the emails of the outbox and hands them to the mail provider.

use std::sync::Arc;

use adapter_provider_email::{EmailDispatch, EmailProvider, Failure};
use platform_auth::ActionTokenKey;
use platform_db::{CommunicationChannel, CommunicationJob, Delivery};
use platform_messages::{write_email, Carrier, EmailText, FailureKind, SendFailure};

#[derive(Clone)]
pub struct EmailCarrier {
    pub provider: Arc<EmailProvider>,
    /// The configured public address of the site.
    pub site: String,
    /// The key of the gateway for links. The database holds only digests of the
    /// tokens, so they are made again here.
    pub token_key: ActionTokenKey,
    /// Of the database this service works on, as the gateway knows it.
    pub shard_id: String,
}

/// A finished email with the address it goes to.
pub struct Outgoing {
    job_id: i64,
    idempotency_key: String,
    destination: String,
    text: EmailText,
}

impl EmailCarrier {
    /// The error is the reason that the operator sees.
    pub fn from_env() -> Result<Self, &'static str> {
        let provider = EmailProvider::from_env()
            .map_err(|error| {
                tracing::error!(%error, "email is off");
                "provider_configuration_invalid"
            })?
            .ok_or("provider_not_configured")?;
        let site = platform_auth::public_site_url().map_err(|error| {
            tracing::error!(%error, "email is off");
            "public_site_url_invalid"
        })?;
        let token_key = platform_messages::secret(
            platform_auth::ACTION_TOKEN_KEY_ENV,
            "universus-local-action-token-key-v1",
        )
        .and_then(|key| ActionTokenKey::new(key.as_bytes().to_vec()).ok())
        .ok_or("action_token_key_invalid")?;
        Ok(Self {
            provider: Arc::new(provider),
            site,
            token_key,
            shard_id: platform_messages::setting("SHARD_ID").unwrap_or_else(|| "shard-1".into()),
        })
    }
}

impl Carrier for EmailCarrier {
    type Message = Outgoing;
    const CHANNEL: CommunicationChannel = CommunicationChannel::Email;

    fn reset_tokens(&self) -> Option<&ActionTokenKey> {
        Some(&self.token_key)
    }

    fn provider_key(&self) -> &str {
        self.provider.provider_key()
    }

    /// Two copies of an email do less harm than none, and both carry the same
    /// `Message-ID` or idempotency key.
    fn repeat_unknown(&self) -> bool {
        true
    }

    fn write(
        &self,
        job: &CommunicationJob,
        delivery: &Delivery,
    ) -> Result<(Outgoing, Option<i32>), &'static str> {
        let text = write_email(
            delivery,
            (&self.shard_id, job.id),
            &self.site,
            &self.token_key,
        )
        .map_err(|reason| reason.0)?;
        let outgoing = Outgoing {
            job_id: job.id,
            idempotency_key: job.idempotency_key.clone(),
            destination: delivery.destination.to_string(),
            text,
        };
        Ok((outgoing, None))
    }

    async fn send(&self, mail: Outgoing) -> Result<String, SendFailure> {
        self.provider
            .dispatch(EmailDispatch {
                job_id: mail.job_id,
                destination: &mail.destination,
                subject: &mail.text.subject,
                text: &mail.text.text,
                html: &mail.text.html,
                unsubscribe_url: mail.text.unsubscribe_url.as_ref().map(|url| url.as_str()),
                idempotency_key: &mail.idempotency_key,
            })
            .await
            .map(|sent| sent.provider_message_id)
            .map_err(|error| SendFailure {
                code: error.reason_code(),
                kind: match error.failure() {
                    Failure::Retry => FailureKind::Retry,
                    Failure::Unknown => FailureKind::Unknown,
                    Failure::Permanent => FailureKind::Permanent,
                    Failure::BadAddress => FailureKind::BadAddress,
                },
            })
    }
}
