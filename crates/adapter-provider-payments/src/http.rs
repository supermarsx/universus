//! The only way this crate talks to a gateway.
//!
//! One fixed origin per gateway, no redirects, short timeouts, a limit on the
//! size of an answer and a bounded number of repeats.

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use reqwest::{Client, Method, Response};
use serde_json::Value;
use url::Url;

use crate::{PaymentError, Provider, Secret};

const ATTEMPTS: u32 = 3;
const LARGEST_ANSWER: usize = 2 * 1024 * 1024;
/// A day's report is larger than any other answer.
const LARGEST_REPORT: usize = 32 * 1024 * 1024;
const LONGEST_PAUSE: Duration = Duration::from_secs(3);

/// Where a gateway's API lives.
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    pub base: Url,
    /// A local fake server. Only then are plain HTTP and other page hosts
    /// accepted.
    pub is_test_override: bool,
}

impl Endpoint {
    pub fn official(base: &str) -> Result<Self, &'static str> {
        Ok(Self {
            base: base.parse().map_err(|_| "the gateway address is invalid")?,
            is_test_override: false,
        })
    }

    /// Accepts a local address, and only outside production.
    pub fn test_override(base: &str, environment: &str) -> Result<Self, &'static str> {
        if platform_auth::production_like_environment(environment) {
            return Err("a test address is not allowed in production");
        }
        let base: Url = base
            .trim_end_matches('/')
            .parse()
            .map_err(|_| "the test address is not a URL")?;
        // A name without a dot is a container on the same Compose network.
        let local = match base.host() {
            Some(url::Host::Domain(name)) => !name.contains('.'),
            Some(url::Host::Ipv4(address)) => address.is_loopback(),
            Some(url::Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        };
        if !local || !matches!(base.scheme(), "http" | "https") || !base.username().is_empty() {
            return Err("the test address must be on this machine");
        }
        Ok(Self {
            base,
            is_test_override: true,
        })
    }

    /// Checks a page address from the gateway before a buyer is sent there.
    pub fn page_url(
        &self,
        provider: Provider,
        address: &str,
        domains: &[&str],
    ) -> Result<Url, PaymentError> {
        let refused = PaymentError::UnexpectedResponse {
            provider,
            what: "a checkout address on a foreign host",
        };
        let Ok(url) = address.parse::<Url>() else {
            return Err(refused);
        };
        let host = url.host_str().unwrap_or_default();
        let official = url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && domains.iter().any(|domain| {
                host == *domain
                    || host
                        .strip_suffix(domain)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            });
        let local = self.is_test_override && url.origin() == self.base.origin();
        if official || local {
            Ok(url)
        } else {
            Err(refused)
        }
    }
}

/// When a failed request may be sent again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repeat {
    /// The gateway recognises the repetition, or repeating changes nothing.
    Always,
    /// Only if the gateway surely did nothing.
    IfNotPerformed,
}

pub(crate) struct Call {
    pub method: Method,
    pub path: String,
    pub headers: HeaderMap,
    pub body: Option<(&'static str, Vec<u8>)>,
    pub repeat: Repeat,
}

impl Call {
    pub fn get(path: impl Into<String>) -> Self {
        Self::new(Method::GET, path)
    }

    pub fn new(method: Method, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            headers: HeaderMap::new(),
            body: None,
            repeat: Repeat::Always,
        }
    }

    pub fn json(mut self, body: &Value) -> Self {
        self.body = Some(("application/json", body.to_string().into_bytes()));
        self
    }

    pub fn form(mut self, fields: &[(&str, String)]) -> Self {
        let mut text = url::form_urlencoded::Serializer::new(String::new());
        for (name, value) in fields {
            text.append_pair(name, value);
        }
        self.body = Some((
            "application/x-www-form-urlencoded",
            text.finish().into_bytes(),
        ));
        self
    }

    pub fn header(mut self, name: &'static str, value: &str) -> Self {
        if let Ok(value) = HeaderValue::from_str(value) {
            self.headers.insert(HeaderName::from_static(name), value);
        }
        self
    }

    pub fn repeat(mut self, repeat: Repeat) -> Self {
        self.repeat = repeat;
        self
    }
}

/// A header that reqwest and hyper leave out of their own debug output.
pub(crate) fn secret_header(prefix: &str, secret: &Secret) -> Result<HeaderValue, &'static str> {
    let mut value = HeaderValue::from_str(&format!("{prefix}{}", secret.expose()))
        .map_err(|_| "a credential contains characters that are not allowed")?;
    value.set_sensitive(true);
    Ok(value)
}

#[derive(Debug)]
pub(crate) struct Http {
    client: Client,
    pub endpoint: Endpoint,
    provider: Provider,
    largest_answer: usize,
}

enum Failure {
    /// Give up with this error.
    Final(PaymentError),
    /// Worth another attempt.
    Passing {
        performed: Performed,
        pause: Option<Duration>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Performed {
    No,
    Unknown,
}

impl Http {
    pub fn new(provider: Provider, endpoint: Endpoint) -> Result<Self, &'static str> {
        Self::with_limits(provider, endpoint, Duration::from_secs(10), LARGEST_ANSWER)
    }

    /// For downloading reports.
    pub fn for_reports(provider: Provider, endpoint: Endpoint) -> Result<Self, &'static str> {
        Self::with_limits(provider, endpoint, Duration::from_secs(20), LARGEST_REPORT)
    }

    fn with_limits(
        provider: Provider,
        endpoint: Endpoint,
        timeout: Duration,
        largest_answer: usize,
    ) -> Result<Self, &'static str> {
        let mut builder = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(timeout)
            .https_only(!endpoint.is_test_override)
            .user_agent("universus-payments/1");
        if endpoint.is_test_override {
            builder = builder.no_proxy();
        }
        Ok(Self {
            client: builder
                .build()
                .map_err(|_| "the HTTP client could not be created")?,
            endpoint,
            provider,
            largest_answer,
        })
    }

    fn unexpected(&self, what: &'static str) -> PaymentError {
        PaymentError::UnexpectedResponse {
            provider: self.provider,
            what,
        }
    }

    /// Sends a call and returns the JSON of a 2xx answer.
    pub async fn send(&self, call: &Call) -> Result<Value, PaymentError> {
        let body = self.send_raw(call).await?;
        serde_json::from_slice(&body).map_err(|_| self.unexpected("an answer that is not JSON"))
    }

    pub async fn send_raw(&self, call: &Call) -> Result<Vec<u8>, PaymentError> {
        let address = format!(
            "{}{}",
            self.endpoint.base.as_str().trim_end_matches('/'),
            call.path
        );
        let url: Url = address
            .parse()
            .map_err(|_| PaymentError::InvalidRequest("an id is malformed"))?;
        if url.origin() != self.endpoint.base.origin() {
            return Err(PaymentError::InvalidRequest("an id is malformed"));
        }

        let mut outcome_unknown = false;
        for attempt in 1..=ATTEMPTS {
            match self.attempt(call, url.clone()).await {
                Ok(body) => return Ok(body),
                Err(Failure::Final(error)) => return Err(error),
                Err(Failure::Passing { performed, pause }) => {
                    let changes_something = call.method != Method::GET;
                    outcome_unknown |= changes_something && performed == Performed::Unknown;
                    let may_repeat = call.repeat == Repeat::Always || performed == Performed::No;
                    if attempt == ATTEMPTS || !may_repeat {
                        break;
                    }
                    tokio::time::sleep(pause.unwrap_or_else(|| backoff(attempt))).await;
                }
            }
        }
        Err(PaymentError::Unavailable {
            provider: self.provider,
            outcome_unknown,
        })
    }

    async fn attempt(&self, call: &Call, url: Url) -> Result<Vec<u8>, Failure> {
        let mut request = self
            .client
            .request(call.method.clone(), url)
            .headers(call.headers.clone());
        if let Some((content_type, body)) = &call.body {
            request = request
                .header(CONTENT_TYPE, *content_type)
                .body(body.clone());
        }
        // The transport error is dropped on purpose: its text contains the URL.
        let response = request.send().await.map_err(|error| Failure::Passing {
            performed: if error.is_connect() {
                Performed::No
            } else {
                Performed::Unknown
            },
            pause: None,
        })?;
        let status = response.status().as_u16();
        let advice = response
            .headers()
            .get("stripe-should-retry")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let pause = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .map(|wait| Duration::from_secs(wait).min(LONGEST_PAUSE));
        let body = self.read(response).await?;
        if (200..300).contains(&status) {
            return Ok(body);
        }
        if (300..400).contains(&status) {
            return Err(Failure::Final(
                self.unexpected("a redirect, which is never followed"),
            ));
        }

        let passing = match advice.as_deref() {
            Some("true") => true,
            Some("false") => false,
            // 409: the same key is still being worked on (Stripe, Mollie).
            _ => matches!(status, 408 | 429 | 500 | 502 | 503 | 504),
        } || (status == 409 && call.repeat == Repeat::Always);
        if passing || status >= 500 {
            let performed = match status {
                // Mollie states that nothing happened on a 503.
                429 | 503 => Performed::No,
                _ => Performed::Unknown,
            };
            if passing {
                return Err(Failure::Passing { performed, pause });
            }
            return Err(Failure::Final(PaymentError::Unavailable {
                provider: self.provider,
                outcome_unknown: call.method != Method::GET,
            }));
        }
        Err(Failure::Final(match status {
            401 => PaymentError::CredentialsRejected(self.provider),
            404 => PaymentError::NotFound(self.provider),
            _ => PaymentError::Rejected {
                provider: self.provider,
                status,
                code: error_code(&body),
            },
        }))
    }

    async fn read(&self, mut response: Response) -> Result<Vec<u8>, Failure> {
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() > self.largest_answer => {
                    return Err(Failure::Final(
                        self.unexpected("an answer that is too large"),
                    ));
                }
                Ok(Some(chunk)) => body.extend_from_slice(&chunk),
                Ok(None) => return Ok(body),
                Err(_) => {
                    return Err(Failure::Passing {
                        performed: Performed::Unknown,
                        pause: None,
                    })
                }
            }
        }
    }
}

fn backoff(attempt: u32) -> Duration {
    // The clock's low digits spread out clients that failed together.
    let spread = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| u64::from(since.subsec_nanos()) % 100);
    Duration::from_millis(200 * u64::from(attempt).pow(2) + spread)
}

/// The gateway's short code for an error, never its text: the text can repeat
/// what was sent.
fn error_code(body: &[u8]) -> Option<String> {
    let json: Value = serde_json::from_slice(body).ok()?;
    [
        "/error/code",
        "/error/type",
        "/details/0/issue",
        "/name",
        "/errorCode",
        "/field",
    ]
    .iter()
    .filter_map(|path| json.pointer(path)?.as_str())
    .find(|code| {
        (1..=64).contains(&code.len())
            && code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
    })
    .map(str::to_owned)
}

/// An id that is safe to put in a path.
pub(crate) fn id(value: &str) -> Result<&str, PaymentError> {
    if (1..=255).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        Ok(value)
    } else {
        Err(PaymentError::InvalidRequest("an id is malformed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_address_must_be_local_and_outside_production() {
        for environment in ["production", "PROD", "staging", "", "tset"] {
            assert!(Endpoint::test_override("http://127.0.0.1:1", environment).is_err());
        }
        for local in [
            "http://127.0.0.1:9000/",
            "http://[::1]:9000",
            "http://localhost:9000",
            "http://payment-fakes:9000",
        ] {
            assert!(Endpoint::test_override(local, "test").is_ok(), "{local}");
        }
        for foreign in [
            "https://api.stripe.com",
            "http://10.0.0.5",
            "https://evil.example",
            "ftp://localhost",
            "http://user@localhost",
        ] {
            assert!(
                Endpoint::test_override(foreign, "test").is_err(),
                "{foreign}"
            );
        }
    }

    #[test]
    fn buyers_are_only_sent_to_the_gateways_pages() {
        let endpoint = Endpoint::official("https://api.stripe.com").unwrap();
        let page = |url| endpoint.page_url(Provider::Stripe, url, &["stripe.com"]);
        assert!(page("https://checkout.stripe.com/c/pay/cs_1").is_ok());
        for bad in [
            "https://evilstripe.com/x",
            "https://stripe.com.evil.example/x",
            "http://checkout.stripe.com/x",
            "https://user@checkout.stripe.com/x",
            "https://checkout.stripe.com:444/x",
            "javascript:alert(1)",
        ] {
            assert!(page(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ids_cannot_change_the_path() {
        for bad in ["", "../x", "a/b", "a?b", "a#b", "a%2fb", "a b"] {
            assert!(id(bad).is_err(), "{bad}");
        }
        assert!(id("cs_test_a1-B2").is_ok());
    }

    #[test]
    fn only_short_codes_leave_an_error_answer() {
        let code = |body: &str| error_code(body.as_bytes());
        assert_eq!(
            code(r#"{"error":{"code":"card_declined","message":"buyer@example.com"}}"#),
            Some("card_declined".into())
        );
        assert_eq!(code(r#"{"error":{"code":"buyer@example.com"}}"#), None);
        assert_eq!(
            code(r#"{"name":"UNPROCESSABLE_ENTITY","details":[{"issue":"ORDER_NOT_APPROVED"}]}"#),
            Some("ORDER_NOT_APPROVED".into())
        );
    }
}
