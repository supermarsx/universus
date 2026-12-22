//! Finds the address of the real client behind configured proxies.
//!
//! `X-Forwarded-For` can be written by anyone. It is read only while the
//! machine that handed over the request is a configured proxy, from the last
//! entry backwards, and never further than the first address that is not one.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Comma-separated addresses, networks (`10.0.0.0/8`) and host names.
pub const TRUSTED_PROXIES_ENV: &str = "TRUSTED_PROXIES";
pub const FORWARDED_FOR_HEADER: &str = "x-forwarded-for";

const HOST_REFRESH: Duration = Duration::from_secs(30);
const HOST_RETRY: Duration = Duration::from_secs(2);
const HOST_STALE_LIMIT: Duration = Duration::from_secs(300);
const MAX_HOPS: usize = 32;

#[derive(Clone, Default)]
pub struct TrustedProxies {
    networks: Vec<(IpAddr, u8)>,
    hosts: Vec<String>,
    resolved: Arc<Mutex<HashMap<String, ResolvedHost>>>,
}

#[derive(Clone)]
struct ResolvedHost {
    addresses: Vec<IpAddr>,
    tried_at: Instant,
    succeeded_at: Instant,
}

impl std::fmt::Debug for TrustedProxies {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TrustedProxies")
            .field("networks", &self.networks)
            .field("hosts", &self.hosts)
            .finish()
    }
}

impl TrustedProxies {
    pub fn from_env() -> Result<Self, String> {
        Self::parse(&std::env::var(TRUSTED_PROXIES_ENV).unwrap_or_default())
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        let mut proxies = Self::default();
        for entry in value.split(',').map(str::trim).filter(|v| !v.is_empty()) {
            let invalid = || format!("{TRUSTED_PROXIES_ENV} contains the invalid entry {entry:?}");
            if let Ok(address) = entry.parse::<IpAddr>() {
                let address = address.to_canonical();
                proxies.networks.push((address, bits(address)));
            } else if let Some((address, prefix)) = entry.split_once('/') {
                let address = address.parse::<IpAddr>().map_err(|_| invalid())?;
                let prefix = prefix.parse::<u8>().map_err(|_| invalid())?;
                // A zero prefix would trust everyone.
                if prefix == 0 || prefix > bits(address) {
                    return Err(invalid());
                }
                proxies.networks.push((address, prefix));
            } else if entry.bytes().any(|byte| byte.is_ascii_alphabetic())
                && entry
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
            {
                proxies.hosts.push(entry.to_string());
            } else {
                return Err(invalid());
            }
        }
        Ok(proxies)
    }

    pub fn is_empty(&self) -> bool {
        self.networks.is_empty() && self.hosts.is_empty()
    }

    /// The client's address. `forwarded` are the values of all
    /// `X-Forwarded-For` headers, in order.
    pub async fn client_address<'a>(
        &self,
        peer: IpAddr,
        forwarded: impl IntoIterator<Item = &'a str>,
    ) -> IpAddr {
        let mut current = peer.to_canonical();
        if self.is_empty() {
            return current;
        }
        let entries: Vec<&str> = forwarded
            .into_iter()
            .flat_map(|value| value.split(','))
            .collect();
        for entry in entries.into_iter().rev().take(MAX_HOPS) {
            if !self.trusts(current).await {
                break;
            }
            let Some(address) = parse_hop(entry) else {
                break;
            };
            current = address;
        }
        current
    }

    pub async fn trusts(&self, address: IpAddr) -> bool {
        if self
            .networks
            .iter()
            .any(|(network, prefix)| contains(*network, *prefix, address))
        {
            return true;
        }
        for host in &self.hosts {
            if self.host_has(host, address).await {
                return true;
            }
        }
        false
    }

    async fn host_has(&self, host: &str, address: IpAddr) -> bool {
        let known = self.lock().get(host).cloned();
        if let Some(known) = &known {
            let has = known.addresses.contains(&address);
            // Look again soon after a miss: a restarted container has a new address.
            let wait = if has { HOST_REFRESH } else { HOST_RETRY };
            if known.tried_at.elapsed() < wait {
                return has;
            }
        }
        let now = Instant::now();
        let answer = tokio::time::timeout(HOST_RETRY, tokio::net::lookup_host((host, 0))).await;
        let entry = match (answer, known) {
            (Ok(Ok(addresses)), _) => ResolvedHost {
                addresses: addresses.map(|found| found.ip().to_canonical()).collect(),
                tried_at: now,
                succeeded_at: now,
            },
            (_, Some(known)) if known.succeeded_at.elapsed() < HOST_STALE_LIMIT => ResolvedHost {
                tried_at: now,
                ..known
            },
            _ => ResolvedHost {
                addresses: Vec::new(),
                tried_at: now,
                succeeded_at: now,
            },
        };
        let has = entry.addresses.contains(&address);
        self.lock().insert(host.to_string(), entry);
        has
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, ResolvedHost>> {
        self.resolved
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// What a limit per address counts. One IPv6 customer usually holds a whole
/// /64, so counting single IPv6 addresses would limit nobody.
pub fn address_block(address: IpAddr) -> String {
    match address.to_canonical() {
        IpAddr::V4(address) => address.to_string(),
        IpAddr::V6(address) => {
            let [a, b, c, d, ..] = address.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
        }
    }
}

fn parse_hop(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    entry
        .parse::<IpAddr>()
        .ok()
        .or_else(|| entry.parse::<SocketAddr>().ok().map(|socket| socket.ip()))
        .map(|address| address.to_canonical())
}

fn bits(address: IpAddr) -> u8 {
    if address.is_ipv4() {
        32
    } else {
        128
    }
}

fn contains(network: IpAddr, prefix: u8, address: IpAddr) -> bool {
    match (network, address) {
        (IpAddr::V4(network), IpAddr::V4(address)) => {
            let shift = 32 - u32::from(prefix);
            u32::from(network) >> shift == u32::from(address) >> shift
        }
        (IpAddr::V6(network), IpAddr::V6(address)) => {
            let shift = 128 - u32::from(prefix);
            u128::from(network) >> shift == u128::from(address) >> shift
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn resolve(proxies: &str, peer: &str, forwarded: &[&str]) -> String {
        TrustedProxies::parse(proxies)
            .unwrap()
            .client_address(peer.parse().unwrap(), forwarded.iter().copied())
            .await
            .to_string()
    }

    #[tokio::test]
    async fn headers_from_anyone_but_a_proxy_are_ignored() {
        for proxies in ["", "10.0.0.2", "10.0.0.0/24"] {
            assert_eq!(
                resolve(proxies, "203.0.113.9", &["1.1.1.1"]).await,
                "203.0.113.9"
            );
        }
        assert_eq!(resolve("", "10.0.0.2", &["1.1.1.1"]).await, "10.0.0.2");
    }

    #[tokio::test]
    async fn only_the_part_written_by_proxies_is_believed() {
        // The client sent "1.1.1.1"; the proxy appended the address it saw.
        assert_eq!(
            resolve("10.0.0.2", "10.0.0.2", &["1.1.1.1, 203.0.113.9"]).await,
            "203.0.113.9"
        );
        assert_eq!(
            resolve("10.0.0.2", "10.0.0.2", &["1.1.1.1", "203.0.113.9"]).await,
            "203.0.113.9"
        );
        assert_eq!(
            resolve(
                "10.0.0.0/24",
                "10.0.0.2",
                &["1.1.1.1, 203.0.113.9, 10.0.0.7"]
            )
            .await,
            "203.0.113.9"
        );
    }

    #[tokio::test]
    async fn unusable_headers_fall_back_to_the_proxy() {
        for forwarded in [&[][..], &["garbage"], &["1.1.1.1, "]] {
            assert_eq!(resolve("10.0.0.2", "10.0.0.2", forwarded).await, "10.0.0.2");
        }
    }

    #[tokio::test]
    async fn ports_mapped_addresses_and_ipv6_are_understood() {
        assert_eq!(
            resolve("10.0.0.2", "::ffff:10.0.0.2", &["203.0.113.9:50"]).await,
            "203.0.113.9"
        );
        assert_eq!(
            resolve("fd00::/8", "fd00::1", &["[2001:db8::1]:50"]).await,
            "2001:db8::1"
        );
    }

    #[tokio::test]
    async fn host_names_are_resolved() {
        let proxies = TrustedProxies::parse("localhost").unwrap();
        assert!(proxies.trusts("127.0.0.1".parse().unwrap()).await);
        assert!(!proxies.trusts("203.0.113.9".parse().unwrap()).await);
        let unknown = TrustedProxies::parse("no-such-host.invalid").unwrap();
        assert!(!unknown.trusts("127.0.0.1".parse().unwrap()).await);
    }

    #[test]
    fn mistakes_and_trust_in_everyone_are_refused() {
        for value in [
            "0.0.0.0/0",
            "::/0",
            "10.0.0.0/33",
            "10.0.0",
            "http://proxy",
            "*",
        ] {
            assert!(TrustedProxies::parse(value).is_err(), "{value}");
        }
        assert!(TrustedProxies::parse(" , ").unwrap().is_empty());
    }

    #[test]
    fn an_ipv6_customer_counts_as_one() {
        let block = |value: &str| address_block(value.parse().unwrap());
        assert_eq!(block("2001:db8:1:2::1"), block("2001:db8:1:2:ffff::9"));
        assert_ne!(block("2001:db8:1:2::1"), block("2001:db8:1:3::1"));
        assert_eq!(block("::ffff:192.0.2.1"), "192.0.2.1");
    }
}
