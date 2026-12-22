//! Recognises the secret address without knowing it.
//!
//! The admin API hands out the SHA-256 of the address. The digest is kept and
//! read again every second, so a request for any other page costs one hash and
//! no question to another service, whatever it asks for. A match is confirmed
//! at the admin API before anything is served, so a replaced address stops
//! working with the next request.

use std::sync::{Arc, RwLock, Weak};
use std::time::Duration;

use subtle::ConstantTimeEq;

const POLL_EVERY: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(3);

type Digest = [u8; 32];

#[derive(Clone)]
pub(crate) struct SiteAddress {
    client: reqwest::Client,
    url: String,
    known: Arc<RwLock<Option<Digest>>>,
}

impl SiteAddress {
    pub(crate) fn new(client: reqwest::Client, admin_api_url: &str) -> Self {
        let address = Self {
            client,
            url: format!("{admin_api_url}/api/admin/site-address"),
            known: Arc::default(),
        };
        tokio::spawn(watch(
            address.client.clone(),
            address.url.clone(),
            Arc::downgrade(&address.known),
        ));
        address
    }

    /// Whether the first part of a path is the address, as far as known.
    pub(crate) fn matches(&self, segment: &str) -> bool {
        let digest = platform_auth::site_slug_digest(segment);
        let known = self.known();
        // Compared in either case, so that the time tells nothing.
        let equal = bool::from(digest.ct_eq(&known.unwrap_or_default()));
        known.is_some() && equal
    }

    /// Asks whether it still is the address. An error means that nobody knows.
    pub(crate) async fn confirm(&self, segment: &str) -> Result<bool, String> {
        let current = fetch(&self.client, &self.url).await?;
        remember(&self.known, current);
        Ok(platform_auth::site_slug_digest(segment)
            .ct_eq(&current)
            .into())
    }

    pub(crate) fn is_known(&self) -> bool {
        self.known().is_some()
    }

    fn known(&self) -> Option<Digest> {
        *self
            .known
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn remember(known: &RwLock<Option<Digest>>, digest: Digest) {
    *known
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(digest);
}

async fn watch(client: reqwest::Client, url: String, known: Weak<RwLock<Option<Digest>>>) {
    let mut failing = false;
    loop {
        let answer = fetch(&client, &url).await;
        let Some(known) = known.upgrade() else {
            return;
        };
        match answer {
            Ok(digest) => {
                remember(&known, digest);
                failing = false;
            }
            Err(error) if !failing => {
                tracing::warn!(%error, "the admin API does not tell the address of the admin site");
                failing = true;
            }
            Err(_) => {}
        }
        drop(known);
        tokio::time::sleep(POLL_EVERY).await;
    }
}

async fn fetch(client: &reqwest::Client, url: &str) -> Result<Digest, String> {
    #[derive(serde::Deserialize)]
    struct Answer {
        data: Data,
    }
    #[derive(serde::Deserialize)]
    struct Data {
        digest: String,
    }
    let plain = |error: reqwest::Error| error.without_url().to_string();
    let answer: Answer = client
        .get(url)
        .timeout(TIMEOUT)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(plain)?
        .json()
        .await
        .map_err(plain)?;
    parse_digest(&answer.data.digest).ok_or_else(|| "the digest is not valid".to_string())
}

fn parse_digest(text: &str) -> Option<Digest> {
    let mut digest = Digest::default();
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    for (index, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_address_matches_and_none_before_it_is_known() {
        let slug = "abcdefghijklmnopqrstuvwxyz234567".to_string();
        let address = SiteAddress {
            client: reqwest::Client::new(),
            url: String::new(),
            known: Arc::default(),
        };
        assert!(!address.matches(&slug));
        remember(&address.known, platform_auth::site_slug_digest(&slug));
        assert!(address.matches(&slug));
        for other in ["", &slug[1..], &slug.to_uppercase(), &format!("{slug}a")] {
            assert!(!address.matches(other), "{other}");
        }
    }

    #[test]
    fn a_digest_is_64_hexadecimal_digits() {
        assert_eq!(parse_digest(&"0f".repeat(32)), Some([15; 32]));
        for wrong in ["", "0f", &"zz".repeat(32), &"é".repeat(32)] {
            assert_eq!(parse_digest(wrong), None);
        }
    }
}
