//! The one request this crate makes: to the endpoint in the settings and never
//! to where that redirects, not to a private address unless the settings allow
//! it, with limits on time and size. As in `adapter-provider-oidc`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use reqwest::{Client, StatusCode};
use serde_json::Value;
use url::{Host, Url};

use crate::config::LlmConfig;
use crate::LlmError;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ANSWER_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct Outbound {
    client: Client,
    endpoint: Url,
}

impl Outbound {
    pub(crate) fn new(config: &LlmConfig) -> Result<Self, String> {
        let endpoint = checked(&config.endpoint, config.allow_private)
            .map_err(|problem| format!("ANTICHEAT_LLM_ENDPOINT is refused: {problem}"))?;
        let client = Client::builder()
            .user_agent("universus")
            .connect_timeout(CONNECT_TIMEOUT)
            // From the first byte sent to the last one received.
            .timeout(config.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            // A proxy from the environment would resolve names by itself.
            .no_proxy()
            .dns_resolver(Arc::new(CheckedResolver {
                allow_private: config.allow_private,
            }))
            .build()
            .map_err(|_| "the HTTP client for the language model cannot be built".to_string())?;
        Ok(Self { client, endpoint })
    }

    /// Nothing of a failed answer is passed on: it may quote the request.
    pub(crate) async fn post(
        &self,
        headers: &[(&'static str, &'static str)],
        secret: Option<(&'static str, &str)>,
        body: &Value,
    ) -> Result<Value, LlmError> {
        let mut request = self
            .client
            .post(self.endpoint.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string());
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some((name, value)) = secret {
            let mut value =
                HeaderValue::from_str(value).map_err(|_| LlmError("key_not_accepted"))?;
            value.set_sensitive(true);
            request = request.header(name, value);
        }
        let lost = |error: reqwest::Error| {
            LlmError(if error.is_timeout() {
                "timeout"
            } else {
                "no_answer"
            })
        };
        let mut response = request.send().await.map_err(lost)?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(LlmError("key_not_accepted"))
            }
            StatusCode::TOO_MANY_REQUESTS => return Err(LlmError("provider_busy")),
            status if status.is_server_error() => return Err(LlmError("provider_error")),
            _ => return Err(LlmError("request_not_accepted")),
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(lost)? {
            if bytes.len() + chunk.len() > MAX_ANSWER_BYTES {
                return Err(LlmError("answer_too_large"));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| LlmError("invalid_answer"))
    }
}

fn checked(address: &str, allow_private: bool) -> Result<Url, &'static str> {
    let url = Url::parse(address).map_err(|_| "not an address")?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("it must not contain a user, a password or a fragment");
    }
    let literal = match url.host() {
        Some(Host::Ipv4(address)) => Some(IpAddr::V4(address)),
        Some(Host::Ipv6(address)) => Some(IpAddr::V6(address)),
        Some(Host::Domain(_)) => None,
        None => return Err("it names no host"),
    };
    match url.scheme() {
        "https" => {}
        "http" if allow_private && is_this_machine(&url) => {}
        _ => return Err("it must start with https"),
    }
    if literal.is_some_and(|address| !address_allowed(address, allow_private)) {
        return Err("private addresses need ANTICHEAT_LLM_ALLOW_PRIVATE=true");
    }
    Ok(url)
}

fn is_this_machine(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// Checks the addresses that are then connected to, so a name cannot point
/// somewhere else between check and use.
struct CheckedResolver {
    allow_private: bool,
}

impl Resolve for CheckedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let allow_private = self.allow_private;
        Box::pin(async move {
            let addresses: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if addresses
                .iter()
                .any(|address| !address_allowed(address.ip(), allow_private))
            {
                return Err("the name points to a private address".into());
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

fn address_allowed(address: IpAddr, allow_private: bool) -> bool {
    match address {
        IpAddr::V4(address) => v4_allowed(address, allow_private),
        IpAddr::V6(address) => v6_allowed(address, allow_private),
    }
}

/// Link-local addresses stay forbidden in any case: cloud providers answer
/// there with credentials of the machine.
fn v4_allowed(address: Ipv4Addr, allow_private: bool) -> bool {
    let [a, b, c, _] = address.octets();
    if a == 0 || a >= 224 || address.is_link_local() {
        return false;
    }
    let shared = a == 100 && (64..128).contains(&b);
    if address.is_loopback() || address.is_private() || shared {
        return allow_private;
    }
    let special = (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19))
        || address.is_documentation();
    !special
}

fn v6_allowed(address: Ipv6Addr, allow_private: bool) -> bool {
    let parts = address.segments();
    let embedded = |high: u16, low: u16| {
        let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
        v4_allowed(Ipv4Addr::new(a, b, c, d), allow_private)
    };
    if let Some(address) = address.to_ipv4_mapped() {
        return v4_allowed(address, allow_private);
    }
    if address.is_loopback() || parts[0] & 0xfe00 == 0xfc00 {
        return allow_private;
    }
    if parts[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return embedded(parts[6], parts[7]);
    }
    if parts[0] == 0x2002 {
        return embedded(parts[1], parts[2]);
    }
    // Public addresses, without Teredo and documentation.
    parts[0] & 0xe000 == 0x2000 && !(parts[0] == 0x2001 && (parts[1] == 0 || parts[1] == 0xdb8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses_need_permission_and_metadata_is_never_reached() {
        for (address, public, private) in [
            ("93.184.216.34", true, true),
            ("127.0.0.1", false, true),
            ("10.1.2.3", false, true),
            ("172.20.0.5", false, true),
            ("192.168.1.10", false, true),
            ("100.64.0.1", false, true),
            ("169.254.169.254", false, false),
            ("0.0.0.0", false, false),
            ("224.0.0.1", false, false),
            ("255.255.255.255", false, false),
            ("198.18.0.1", false, false),
            ("2606:4700::1111", true, true),
            ("::1", false, true),
            ("::", false, false),
            ("fd00::1", false, true),
            ("fe80::1", false, false),
            ("::ffff:127.0.0.1", false, true),
            ("::ffff:169.254.169.254", false, false),
            ("64:ff9b::7f00:1", false, true),
            ("2002:7f00:1::", false, true),
            ("2001:db8::1", false, false),
            ("ff02::1", false, false),
        ] {
            let parsed = address.parse().unwrap();
            assert_eq!(address_allowed(parsed, false), public, "{address}");
            assert_eq!(address_allowed(parsed, true), private, "{address}");
        }
    }

    #[test]
    fn an_endpoint_is_public_and_encrypted() {
        assert!(checked("https://llm.example.com/v1/chat/completions", false).is_ok());
        for address in [
            "http://llm.example.com/",
            "https://user:pass@llm.example.com/",
            "https://127.0.0.1/",
            "http://127.0.0.1/",
            "https://2130706433/",
            "https://[::1]/",
            "https://10.0.0.1/",
            "https://169.254.169.254/latest/meta-data",
            "file:///etc/passwd",
            "nonsense",
        ] {
            assert!(checked(address, false).is_err(), "{address}");
        }
        assert!(checked("http://localhost:9000/x", true).is_ok());
        assert!(checked("https://10.0.0.1/x", true).is_ok());
        assert!(checked("http://10.0.0.1/x", true).is_err());
        assert!(checked("https://169.254.169.254/", true).is_err());
    }
}
