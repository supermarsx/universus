#![forbid(unsafe_code)]

//! Email providers: SMTP, or one HTTPS endpoint that takes JSON.
//!
//! Debug output and errors never contain an address, a text or a credential.

mod smtp;

use std::fmt::{Debug, Display, Formatter};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::{Host, Url};
use zeroize::Zeroizing;

pub use smtp::SmtpEmailProvider;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderEnvironment {
    Production,
    Staging,
    Development,
    Test,
}

impl ProviderEnvironment {
    fn from_env() -> Result<Self, EmailProviderError> {
        let value = ["UNIVERSUS_ENV", "APP_ENV", "ENVIRONMENT", "RUST_ENV"]
            .into_iter()
            .find_map(|name| std::env::var(name).ok())
            .unwrap_or_else(|| "production".to_string());
        Self::parse(&value)
    }

    fn parse(value: &str) -> Result<Self, EmailProviderError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "production" | "prod" => Ok(Self::Production),
            "staging" | "stage" => Ok(Self::Staging),
            "development" | "dev" | "local" => Ok(Self::Development),
            "test" | "testing" => Ok(Self::Test),
            _ => Err(EmailProviderError::Configuration(
                "runtime environment is invalid",
            )),
        }
    }

    const fn is_local(self) -> bool {
        matches!(self, Self::Development | Self::Test)
    }
}

#[derive(Clone, Copy)]
pub struct EmailDispatch<'a> {
    pub job_id: i64,
    pub destination: &'a str,
    pub subject: &'a str,
    pub text: &'a str,
    pub html: &'a str,
    /// For the one-click headers of RFC 8058.
    pub unsubscribe_url: Option<&'a str>,
    pub idempotency_key: &'a str,
}

impl Debug for EmailDispatch<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmailDispatch")
            .field("job_id", &self.job_id)
            .field("destination", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailDispatchResult {
    pub provider_key: String,
    pub provider_message_id: String,
}

/// The configured provider.
#[derive(Debug, Clone)]
pub enum EmailProvider {
    Smtp(SmtpEmailProvider),
    Http(HttpEmailProvider),
}

/// What a failure means for the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Not taken. Trying later may help.
    Retry,
    /// The provider may have taken it.
    Unknown,
    Permanent,
    BadAddress,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmailProviderError {
    Configuration(&'static str),
    InvalidDispatch(&'static str),
    DispatchFailed { code: &'static str, kind: Failure },
}

impl EmailProviderError {
    pub const fn reason_code(&self) -> &'static str {
        match self {
            Self::Configuration(_) => "provider_configuration_invalid",
            Self::InvalidDispatch(_) => "provider_dispatch_invalid",
            Self::DispatchFailed { code, .. } => code,
        }
    }

    pub const fn failure(&self) -> Failure {
        match self {
            Self::DispatchFailed { kind, .. } => *kind,
            Self::Configuration(_) | Self::InvalidDispatch(_) => Failure::Permanent,
        }
    }
}

impl Display for EmailProviderError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Configuration(reason) => write!(f, "email provider configuration: {reason}"),
            Self::InvalidDispatch(reason) => write!(f, "email dispatch contract: {reason}"),
            Self::DispatchFailed { code, kind } => {
                write!(f, "email provider failed: code={code} kind={kind:?}")
            }
        }
    }
}

impl std::error::Error for EmailProviderError {}

#[derive(Clone)]
pub struct HttpEmailProvider {
    provider_key: String,
    endpoint: String,
    bearer_token: Zeroizing<String>,
    request_timeout: Duration,
    agent: ureq::Agent,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EmailProviderRequest<'a> {
    channel: &'static str,
    job_id: i64,
    destination: &'a str,
    subject: &'a str,
    text: &'a str,
    html: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    unsubscribe_url: Option<&'a str>,
    idempotency_key: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderResponse {
    message_id: String,
}

impl Debug for HttpEmailProvider {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpEmailProvider")
            .field("provider_key", &self.provider_key)
            .field("endpoint", &"[REDACTED]")
            .field("bearer_token", &"[REDACTED]")
            .field("request_timeout", &self.request_timeout)
            .finish()
    }
}

impl HttpEmailProvider {
    pub fn new(
        provider_key: impl Into<String>,
        endpoint: impl Into<String>,
        bearer_token: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, EmailProviderError> {
        Self::new_for_environment(
            provider_key,
            endpoint,
            bearer_token,
            timeout,
            ProviderEnvironment::Production,
        )
    }

    pub fn new_for_environment(
        provider_key: impl Into<String>,
        endpoint: impl Into<String>,
        bearer_token: impl Into<String>,
        timeout: Duration,
        environment: ProviderEnvironment,
    ) -> Result<Self, EmailProviderError> {
        let provider_key = provider_key.into();
        let endpoint = endpoint.into();
        let bearer_token = Zeroizing::new(bearer_token.into());
        validate_tokenish(&provider_key, 2, 64, "provider key is invalid")?;
        validate_endpoint(&endpoint, environment)?;
        if bearer_token.trim().len() < 16 || bearer_token.len() > 4096 {
            return Err(EmailProviderError::Configuration(
                "EMAIL_PROVIDER_BEARER_TOKEN is missing or too short",
            ));
        }
        if timeout.is_zero() || timeout > Duration::from_secs(120) {
            return Err(EmailProviderError::Configuration(
                "email provider timeout is invalid",
            ));
        }
        Ok(Self {
            provider_key,
            endpoint,
            bearer_token,
            request_timeout: timeout,
            agent: ureq::AgentBuilder::new().timeout(timeout).build(),
        })
    }
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

impl EmailProvider {
    /// `None` if `EMAIL_PROVIDER_URL` is empty: email is then off.
    pub fn from_env() -> Result<Option<Self>, EmailProviderError> {
        let Some(address) = setting("EMAIL_PROVIDER_URL") else {
            return Ok(None);
        };
        let timeout = Self::timeout_from_env()?;
        let environment = ProviderEnvironment::from_env()?;
        let provider_key =
            |default: &str| setting("EMAIL_PROVIDER_KEY").unwrap_or_else(|| default.to_string());
        let private_ca = match setting("EMAIL_SMTP_CA_FILE") {
            Some(path) => Some(std::fs::read(path).map_err(|_| {
                EmailProviderError::Configuration("EMAIL_SMTP_CA_FILE cannot be read")
            })?),
            None => None,
        };
        if address.starts_with("http:") || address.starts_with("https:") {
            if private_ca.is_some() {
                return Err(EmailProviderError::Configuration(
                    "EMAIL_SMTP_CA_FILE is for SMTP only",
                ));
            }
            let token = setting("EMAIL_PROVIDER_BEARER_TOKEN").unwrap_or_default();
            return HttpEmailProvider::new_for_environment(
                provider_key("email_http"),
                address,
                token,
                timeout,
                environment,
            )
            .map(|provider| Some(Self::Http(provider)));
        }
        let endpoint = Url::parse(&address)
            .ok()
            .filter(|url| url.username().is_empty() && url.password().is_none())
            .filter(|url| url.query().is_none() && url.fragment().is_none())
            .ok_or(EmailProviderError::Configuration(
                "EMAIL_PROVIDER_URL is invalid or contains credentials",
            ))?;
        let from = setting("EMAIL_FROM").ok_or(EmailProviderError::Configuration(
            "EMAIL_FROM is required for SMTP",
        ))?;
        let credentials = match (
            setting("EMAIL_SMTP_USERNAME"),
            setting("EMAIL_SMTP_PASSWORD"),
        ) {
            (Some(name), Some(password)) => Some((name, password)),
            (None, None) => None,
            _ => {
                return Err(EmailProviderError::Configuration(
                    "EMAIL_SMTP_USERNAME and EMAIL_SMTP_PASSWORD belong together",
                ))
            }
        };
        let provider_key = provider_key("email_smtp");
        validate_tokenish(&provider_key, 2, 64, "provider key is invalid")?;
        SmtpEmailProvider::new(
            provider_key,
            &endpoint,
            &from,
            credentials,
            timeout,
            environment,
            private_ca.as_deref(),
        )
        .map(|provider| Some(Self::Smtp(provider)))
    }

    /// The longest time one message may take.
    pub fn timeout_from_env() -> Result<Duration, EmailProviderError> {
        setting("EMAIL_PROVIDER_TIMEOUT_SECONDS")
            .map_or(Some(15), |value| value.parse().ok())
            .filter(|seconds| (1..=120).contains(seconds))
            .map(Duration::from_secs)
            .ok_or(EmailProviderError::Configuration(
                "email provider timeout is invalid",
            ))
    }

    pub fn provider_key(&self) -> &str {
        match self {
            Self::Smtp(provider) => provider.provider_key(),
            Self::Http(provider) => &provider.provider_key,
        }
    }

    pub async fn dispatch(
        &self,
        mail: EmailDispatch<'_>,
    ) -> Result<EmailDispatchResult, EmailProviderError> {
        match self {
            Self::Smtp(provider) => provider.dispatch(mail).await,
            Self::Http(provider) => {
                let body = provider.body(&mail)?;
                let provider = provider.clone();
                tokio::task::spawn_blocking(move || provider.send(&body))
                    .await
                    .unwrap_or(Err(EmailProviderError::DispatchFailed {
                        code: "provider_task_failed",
                        kind: Failure::Unknown,
                    }))
            }
        }
    }
}

fn validate_endpoint(
    endpoint: &str,
    environment: ProviderEnvironment,
) -> Result<(), EmailProviderError> {
    if endpoint.len() > 2048 {
        return Err(EmailProviderError::Configuration(
            "EMAIL_PROVIDER_URL is invalid",
        ));
    }
    let parsed = Url::parse(endpoint)
        .map_err(|_| EmailProviderError::Configuration("EMAIL_PROVIDER_URL is invalid"))?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.host().is_none()
    {
        return Err(EmailProviderError::Configuration(
            "EMAIL_PROVIDER_URL must not contain credentials, query, or fragment",
        ));
    }
    match parsed.scheme() {
        "https" => Ok(()),
        "http" if environment.is_local() && is_loopback(parsed.host()) => Ok(()),
        _ => Err(EmailProviderError::Configuration(
            "EMAIL_PROVIDER_URL requires HTTPS outside explicit loopback development or test mode",
        )),
    }
}

fn is_loopback(host: Option<Host<&str>>) -> bool {
    match host {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

impl HttpEmailProvider {
    fn body(&self, request: &EmailDispatch<'_>) -> Result<Zeroizing<Vec<u8>>, EmailProviderError> {
        validate_dispatch(request)?;
        serde_json::to_vec(&EmailProviderRequest {
            channel: "email",
            job_id: request.job_id,
            destination: request.destination,
            subject: request.subject,
            text: request.text,
            html: request.html,
            unsubscribe_url: request.unsubscribe_url,
            idempotency_key: request.idempotency_key,
        })
        .map(Zeroizing::new)
        .map_err(|_| EmailProviderError::InvalidDispatch("provider request is invalid"))
    }

    fn send(&self, body: &[u8]) -> Result<EmailDispatchResult, EmailProviderError> {
        let authorization = Zeroizing::new(format!("Bearer {}", self.bearer_token.as_str()));
        let response = self
            .agent
            .post(&self.endpoint)
            .set("authorization", authorization.as_str())
            .set("content-type", "application/json")
            .send_bytes(body);

        let response = match response {
            Ok(response) => response,
            Err(ureq::Error::Status(status, _)) => {
                return Err(EmailProviderError::DispatchFailed {
                    code: if status == 429 {
                        "provider_rate_limited"
                    } else if status >= 500 {
                        "provider_server_error"
                    } else {
                        "provider_rejected"
                    },
                    // Refused credentials are the operator's to repair.
                    kind: if matches!(status, 401 | 403 | 408 | 429 | 500..=599) {
                        Failure::Retry
                    } else {
                        Failure::Permanent
                    },
                });
            }
            Err(ureq::Error::Transport(_)) => {
                return Err(EmailProviderError::DispatchFailed {
                    code: "provider_unreachable",
                    kind: Failure::Unknown,
                });
            }
        };
        let body: ProviderResponse =
            response
                .into_json()
                .map_err(|_| EmailProviderError::DispatchFailed {
                    code: "provider_response_invalid",
                    kind: Failure::Unknown,
                })?;
        let message_id = body.message_id;
        if message_id.trim().is_empty() || message_id.len() > 256 {
            return Err(EmailProviderError::DispatchFailed {
                code: "provider_response_invalid",
                kind: Failure::Unknown,
            });
        }
        Ok(EmailDispatchResult {
            provider_key: self.provider_key.clone(),
            provider_message_id: message_id,
        })
    }
}

fn validate_dispatch(request: &EmailDispatch<'_>) -> Result<(), EmailProviderError> {
    if request.job_id <= 0 {
        return Err(EmailProviderError::InvalidDispatch("job id is invalid"));
    }
    let Some((local, domain)) = request.destination.split_once('@') else {
        return Err(EmailProviderError::InvalidDispatch(
            "resolved destination is invalid",
        ));
    };
    if local.is_empty()
        || domain.len() < 3
        || request.destination.len() > 320
        || request.destination.chars().any(char::is_whitespace)
    {
        return Err(EmailProviderError::InvalidDispatch(
            "resolved destination is invalid",
        ));
    }
    if request.subject.is_empty() || request.subject.chars().any(char::is_control) {
        return Err(EmailProviderError::InvalidDispatch("subject is invalid"));
    }
    validate_tokenish(
        request.idempotency_key,
        8,
        128,
        "idempotency key is invalid",
    )?;
    Ok(())
}

fn validate_tokenish(
    value: &str,
    minimum: usize,
    maximum: usize,
    message: &'static str,
) -> Result<(), EmailProviderError> {
    if !(minimum..=maximum).contains(&value.len())
        || value.trim() != value
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
    {
        return Err(EmailProviderError::InvalidDispatch(message));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn request<'a>(destination: &'a str) -> EmailDispatch<'a> {
        EmailDispatch {
            job_id: 41,
            destination,
            subject: "Set a new password",
            text: "plain secret-token",
            html: "<p>secret-token</p>",
            unsubscribe_url: None,
            idempotency_key: "email:test:0001",
        }
    }

    fn mock_server(status: &str, body: &str) -> (String, thread::JoinHandle<String>) {
        mock_server_with_delay(status, body, Duration::ZERO)
    }

    fn mock_server_with_delay(
        status: &str,
        body: &str,
        delay: Duration,
    ) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let status = status.to_string();
        let body = body.to_string();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let read = stream.read(&mut chunk).unwrap();
                if read == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..read]);
                if let Some(header_end) = bytes.windows(4).position(|window| window == b"\r\n\r\n")
                {
                    let headers = String::from_utf8_lossy(&bytes[..header_end]);
                    let content_length = headers
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .map(str::to_string)
                        })
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(0);
                    if bytes.len() >= header_end + 4 + content_length {
                        break;
                    }
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            thread::sleep(delay);
            let _ = stream.write_all(response.as_bytes());
            String::from_utf8(bytes).unwrap()
        });
        (format!("http://{address}/send"), handle)
    }

    fn dispatch(
        provider: &HttpEmailProvider,
        mail: EmailDispatch<'_>,
    ) -> Result<EmailDispatchResult, EmailProviderError> {
        provider.send(&provider.body(&mail)?)
    }

    #[test]
    fn http_provider_dispatches_registered_identity_to_local_mock() {
        let (url, server) = mock_server("200 OK", r#"{"messageId":"provider-41"}"#);
        let provider = HttpEmailProvider::new_for_environment(
            "email_http",
            url,
            "test-bearer-token-long-enough",
            Duration::from_secs(2),
            ProviderEnvironment::Test,
        )
        .unwrap();
        let result = dispatch(&provider, request("verified@example.test")).unwrap();
        assert_eq!(result.provider_message_id, "provider-41");
        let received = server.join().unwrap();
        assert!(received.contains("verified@example.test"));
        assert!(received.contains(r#""subject":"Set a new password""#));
        assert!(received.contains("plain secret-token") && received.contains("<p>secret-token"));
        assert!(received.contains("authorization: Bearer test-bearer-token-long-enough"));
    }

    #[test]
    fn provider_errors_and_debug_output_never_expose_destination_or_secret() {
        let (url, server) = mock_server("500 Server Error", r#"{"error":"verified@example.test"}"#);
        let provider = HttpEmailProvider::new_for_environment(
            "email_http",
            url,
            "secret-bearer-token-long-enough",
            Duration::from_secs(2),
            ProviderEnvironment::Test,
        )
        .unwrap();
        let error = dispatch(&provider, request("verified@example.test")).unwrap_err();
        server.join().unwrap();
        assert_eq!(error.reason_code(), "provider_server_error");
        assert!(!error.to_string().contains("verified@example.test"));
        let debug = format!("{provider:?}");
        assert!(!debug.contains("secret-bearer-token-long-enough"));
        assert!(!debug.contains("127.0.0.1"));
    }

    #[test]
    fn debug_output_of_a_message_hides_address_and_text() {
        let debug = format!("{:?}", request("verified@example.test"));
        assert!(!debug.contains("verified") && !debug.contains("secret-token"));
    }

    #[test]
    fn endpoint_security_is_fail_closed() {
        let make = |endpoint, environment| {
            HttpEmailProvider::new_for_environment(
                "email_http",
                endpoint,
                "test-bearer-token-long-enough",
                Duration::from_secs(2),
                environment,
            )
        };
        assert!(make(
            "https://provider.example/send",
            ProviderEnvironment::Production
        )
        .is_ok());
        assert!(make(
            "http://127.0.0.1:9999/send",
            ProviderEnvironment::Production
        )
        .is_err());
        assert!(make("http://provider.example/send", ProviderEnvironment::Test).is_err());
        assert!(make("http://localhost:9999/send", ProviderEnvironment::Test).is_ok());
        assert!(make(
            "https://user:secret@provider.example/send",
            ProviderEnvironment::Production
        )
        .is_err());
        assert!(make(
            "https://provider.example/send?token=secret",
            ProviderEnvironment::Production
        )
        .is_err());
        assert!(make(
            "https://provider.example/send#secret",
            ProviderEnvironment::Production
        )
        .is_err());
        assert_eq!(
            ProviderEnvironment::parse("  PRODUCTION ").unwrap(),
            ProviderEnvironment::Production
        );
        assert_eq!(
            ProviderEnvironment::parse("StAgE").unwrap(),
            ProviderEnvironment::Staging
        );
        assert!(ProviderEnvironment::parse("preview").is_err());
        assert!(ProviderEnvironment::parse(" ").is_err());
    }

    #[test]
    fn a_timeout_is_an_unknown_result_and_the_request_carries_the_idempotency_key() {
        let (url, server) = mock_server_with_delay(
            "200 OK",
            r#"{"messageId":"late-provider-41"}"#,
            Duration::from_millis(150),
        );
        let provider = HttpEmailProvider::new_for_environment(
            "email_http",
            url,
            "test-bearer-token-long-enough",
            Duration::from_millis(30),
            ProviderEnvironment::Test,
        )
        .unwrap();
        let error = dispatch(&provider, request("verified@example.test")).unwrap_err();
        assert_eq!(error.reason_code(), "provider_unreachable");
        assert_eq!(error.failure(), Failure::Unknown);
        let received = server.join().unwrap();
        assert!(received.contains(r#""idempotencyKey":"email:test:0001""#));
        assert!(!error.to_string().contains("verified@example.test"));
    }
}
