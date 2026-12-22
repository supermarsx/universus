//! Requests to a provider: only to known hosts, never to a redirect target,
//! never to a private address unless the settings allow it, with limits on time
//! and size.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, RequestBuilder, StatusCode};
use url::{Host, Url};

use crate::ProviderError;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_ANSWER_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct Outbound {
    client: Client,
    hosts: Vec<String>,
    allow_private: bool,
}

impl Outbound {
    pub(crate) fn new(hosts: Vec<String>, allow_private: bool) -> Result<Self, String> {
        let client = Client::builder()
            .user_agent("universus")
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            // A proxy from the environment would resolve names by itself.
            .no_proxy()
            .dns_resolver(Arc::new(CheckedResolver { allow_private }))
            .build()
            .map_err(|_| "the HTTP client for sign-in providers cannot be built".to_string())?;
        Ok(Self {
            client,
            hosts,
            allow_private,
        })
    }

    /// An address that may be requested, or to which a browser may be sent.
    pub(crate) fn checked(&self, address: &str) -> Result<Url, ProviderError> {
        let url = Url::parse(address).map_err(|_| ProviderError::Refused("invalid_address"))?;
        let host = url
            .host_str()
            .ok_or(ProviderError::Refused("invalid_address"))?;
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            return Err(ProviderError::Refused("invalid_address"));
        }
        if !self.hosts.iter().any(|allowed| allowed == host) {
            return Err(ProviderError::Refused("host_not_allowed"));
        }
        match url.scheme() {
            "https" => {}
            "http" if self.allow_private && is_this_machine(&url) => {}
            _ => return Err(ProviderError::Refused("https_required")),
        }
        let literal = match url.host() {
            Some(Host::Ipv4(address)) => Some(IpAddr::V4(address)),
            Some(Host::Ipv6(address)) => Some(IpAddr::V6(address)),
            _ => None,
        };
        if literal.is_some_and(|address| !address_allowed(address, self.allow_private)) {
            return Err(ProviderError::Refused("private_address"));
        }
        Ok(url)
    }

    pub(crate) fn get(&self, address: &str) -> Result<RequestBuilder, ProviderError> {
        Ok(self.client.get(self.checked(address)?))
    }

    pub(crate) fn post(&self, address: &str) -> Result<RequestBuilder, ProviderError> {
        Ok(self.client.post(self.checked(address)?))
    }
}

/// Sends a request and reads the answer up to the size limit.
pub(crate) async fn send(request: RequestBuilder) -> Result<(StatusCode, Vec<u8>), ProviderError> {
    let mut response = request
        .send()
        .await
        .map_err(|_| ProviderError::Unavailable("no_answer"))?;
    let status = response.status();
    if status.is_redirection() {
        return Err(ProviderError::Refused("redirected"));
    }
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return Err(ProviderError::Unavailable("server_error"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ProviderError::Unavailable("answer_cut_off"))?
    {
        if body.len() + chunk.len() > MAX_ANSWER_BYTES {
            return Err(ProviderError::Refused("answer_too_large"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, body))
}

pub(crate) fn is_this_machine(url: &Url) -> bool {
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
    fn only_known_hosts_over_https() {
        let outbound = Outbound::new(
            vec![
                "id.example.com".into(),
                "127.0.0.1".into(),
                "10.0.0.1".into(),
            ],
            false,
        )
        .unwrap();
        assert!(outbound.checked("https://id.example.com/token").is_ok());
        for address in [
            "http://id.example.com/token",
            "https://id.example.com.evil.example/token",
            "https://evil.example/",
            "https://id.example.com@evil.example/",
            "https://user@id.example.com/",
            "https://127.0.0.1/",
            "http://127.0.0.1/",
            "https://2130706433/",
            "file:///etc/passwd",
            "nonsense",
        ] {
            assert!(outbound.checked(address).is_err(), "{address}");
        }
        let local = Outbound::new(vec!["localhost".into(), "10.0.0.1".into()], true).unwrap();
        assert!(local.checked("http://localhost:9000/x").is_ok());
        assert!(local.checked("https://10.0.0.1/x").is_ok());
        assert!(local.checked("http://10.0.0.1/x").is_err());
    }

    #[tokio::test]
    async fn a_public_name_with_a_private_address_is_not_contacted() {
        let outbound = Outbound::new(vec!["localhost".into()], false).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let request = outbound.get(&format!("https://localhost:{port}/")).unwrap();
        assert_eq!(
            send(request).await,
            Err(ProviderError::Unavailable("no_answer"))
        );
        let contacted = tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
        assert!(contacted.is_err());
    }
}
