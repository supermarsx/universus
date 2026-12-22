//! Delivery by SMTP, which every mail provider and mail server offers.

use std::time::Duration;

use lettre::message::header::{HeaderName, HeaderValue};
use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, CertificateStore, Tls, TlsParameters};
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use sha2::{Digest, Sha256};
use url::Url;

use crate::{
    is_loopback, validate_dispatch, EmailDispatch, EmailDispatchResult, EmailProviderError,
    ProviderEnvironment,
};

#[derive(Clone)]
pub struct SmtpEmailProvider {
    provider_key: String,
    from: Mailbox,
    transport: AsyncSmtpTransport<Tokio1Executor>,
    timeout: Duration,
}

impl std::fmt::Debug for SmtpEmailProvider {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SmtpEmailProvider")
            .field("provider_key", &self.provider_key)
            .finish_non_exhaustive()
    }
}

impl SmtpEmailProvider {
    /// `smtps://host:465` starts encrypted, `smtp://host:587` must switch to
    /// encryption before anything is said, and `smtp+insecure://` stays
    /// unencrypted, which is for local development only.
    ///
    /// With `private_ca` (PEM) only servers with a certificate of that authority
    /// are trusted, and no public one. Certificates are checked in every case.
    pub fn new(
        provider_key: String,
        endpoint: &Url,
        from: &str,
        credentials: Option<(String, String)>,
        timeout: Duration,
        environment: ProviderEnvironment,
        private_ca: Option<&[u8]>,
    ) -> Result<Self, EmailProviderError> {
        let host = endpoint
            .host_str()
            .ok_or(EmailProviderError::Configuration(
                "EMAIL_PROVIDER_URL has no host",
            ))?;
        if !matches!(endpoint.path(), "" | "/") {
            return Err(EmailProviderError::Configuration(
                "EMAIL_PROVIDER_URL for SMTP must not contain a path",
            ));
        }
        let tls = || {
            let parameters = TlsParameters::builder(host.to_string());
            if let Some(pem) = private_ca {
                let invalid = EmailProviderError::Configuration(
                    "EMAIL_SMTP_CA_FILE holds no usable certificates",
                );
                let Ok(authority) = Certificate::from_pem(pem) else {
                    return Err(invalid);
                };
                // Also the only step that reads the certificates.
                return parameters
                    .certificate_store(CertificateStore::None)
                    .add_root_certificate(authority)
                    .build()
                    .map_err(|_| invalid);
            }
            parameters.build().map_err(|_| {
                EmailProviderError::Configuration("EMAIL_PROVIDER_URL has an invalid host")
            })
        };
        let (tls, port) = match endpoint.scheme() {
            "smtps" => (Tls::Wrapper(tls()?), 465),
            "smtp" => (Tls::Required(tls()?), 587),
            "smtp+insecure"
                if private_ca.is_none()
                    && environment.is_local()
                    && (credentials.is_none() || is_loopback(endpoint.host())) =>
            {
                (Tls::None, 25)
            }
            _ => {
                return Err(EmailProviderError::Configuration(
                    "EMAIL_PROVIDER_URL must be smtps, smtp or https",
                ))
            }
        };
        let from: Mailbox = from
            .parse()
            .map_err(|_| EmailProviderError::Configuration("EMAIL_FROM is not an email address"))?;
        let mut transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
            .port(endpoint.port().unwrap_or(port))
            .tls(tls)
            .timeout(Some(timeout));
        if let Some((name, password)) = credentials {
            transport = transport.credentials(Credentials::new(name, password));
        }
        Ok(Self {
            provider_key,
            from,
            transport: transport.build(),
            timeout,
        })
    }

    pub(crate) fn provider_key(&self) -> &str {
        &self.provider_key
    }

    /// SMTP has no key against duplicates. A repeated message has the same
    /// `Message-ID`, by which many mail servers and programs drop the second.
    fn message_id(&self, idempotency_key: &str) -> String {
        let digest = Sha256::digest(idempotency_key.as_bytes());
        let id: String = digest[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("<{id}@{}>", self.from.email.domain())
    }

    fn message(&self, mail: &EmailDispatch<'_>) -> Result<Message, EmailProviderError> {
        let invalid = |_| EmailProviderError::InvalidDispatch("the message cannot be built");
        let to: Address =
            mail.destination
                .parse()
                .map_err(|_| EmailProviderError::DispatchFailed {
                    code: "address_invalid",
                    kind: crate::Failure::BadAddress,
                })?;
        let mut message = Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, to))
            .subject(mail.subject)
            .message_id(Some(self.message_id(mail.idempotency_key)))
            .raw_header(header("Auto-Submitted", "auto-generated".into()));
        if let Some(url) = mail.unsubscribe_url {
            message = message
                .raw_header(header("List-Unsubscribe", format!("<{url}>")))
                .raw_header(header(
                    "List-Unsubscribe-Post",
                    "List-Unsubscribe=One-Click".into(),
                ));
        }
        message
            .multipart(MultiPart::alternative_plain_html(
                mail.text.to_string(),
                mail.html.to_string(),
            ))
            .map_err(invalid)
    }

    pub(crate) async fn dispatch(
        &self,
        mail: EmailDispatch<'_>,
    ) -> Result<EmailDispatchResult, EmailProviderError> {
        validate_dispatch(&mail)?;
        let message = self.message(&mail)?;
        let failed = |code, kind| Err(EmailProviderError::DispatchFailed { code, kind });
        use crate::Failure::{BadAddress, Permanent, Retry, Unknown};
        // The transport limits each step; this limits all of them together.
        match tokio::time::timeout(self.timeout, self.transport.send(message)).await {
            Ok(Ok(_)) => Ok(EmailDispatchResult {
                provider_key: self.provider_key.clone(),
                provider_message_id: self.message_id(mail.idempotency_key),
            }),
            Err(_) => failed("provider_timeout", Unknown),
            Ok(Err(error)) => {
                let code = error.status().map(u16::from);
                // The answer can hold the address, so it is searched for codes
                // of RFC 3463 and never passed on.
                let answer = std::error::Error::source(&error)
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let says =
                    |codes: &[&str]| answer.split_whitespace().any(|word| codes.contains(&word));
                match code {
                    Some(530 | 534 | 535 | 538) => failed("provider_refused_login", Retry),
                    // About the receiver. Codes about the sender are our mistake
                    // and must not block a player's address.
                    Some(500..=599) if says(&["5.1.1", "5.1.2", "5.1.3", "5.1.6", "5.1.10"]) => {
                        failed("address_unknown", BadAddress)
                    }
                    Some(500..=599) if says(&["5.7.0", "5.7.1", "5.7.8", "5.1.7", "5.1.8"]) => {
                        failed("provider_policy", Retry)
                    }
                    Some(500..=599) => failed("provider_rejected", Permanent),
                    Some(_) => failed("provider_deferred", Retry),
                    None => failed("provider_unreachable", Unknown),
                }
            }
        }
    }
}

fn header(name: &'static str, value: String) -> HeaderValue {
    HeaderValue::new(HeaderName::new_from_ascii_str(name), value)
}
