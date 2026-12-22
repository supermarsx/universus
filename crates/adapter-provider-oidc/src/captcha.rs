//! An optional third-party check, as an alternative to the site's own proof of
//! work. Off unless configured; the browser loads it only after consent.

use serde::Deserialize;
use zeroize::Zeroizing;

use crate::http::{send, Outbound};
use crate::ProviderError;

const MAX_ANSWER_LENGTH: usize = 8 * 1024;

#[derive(Clone)]
pub struct Captcha {
    /// `turnstile`. hCaptcha would need wildcard hosts in the site's policy.
    pub provider: &'static str,
    pub site_key: String,
    secret: Zeroizing<String>,
    address: String,
    outbound: Outbound,
}

impl std::fmt::Debug for Captcha {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Captcha({})", self.provider)
    }
}

impl Captcha {
    /// From `CAPTCHA_PROVIDER`, `CAPTCHA_SITE_KEY` and `CAPTCHA_SECRET`.
    pub fn from_settings(
        variable: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, String> {
        let setting = |name: &str| {
            variable(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let Some(provider) = setting("CAPTCHA_PROVIDER") else {
            return Ok(None);
        };
        let (provider, address) = match provider.as_str() {
            "turnstile" => (
                "turnstile",
                "https://challenges.cloudflare.com/turnstile/v0/siteverify",
            ),
            _ => return Err("CAPTCHA_PROVIDER must be turnstile or empty".to_string()),
        };
        let site_key = setting("CAPTCHA_SITE_KEY").ok_or("CAPTCHA_SITE_KEY is missing")?;
        let secret = setting("CAPTCHA_SECRET").ok_or("CAPTCHA_SECRET is missing")?;
        Self::at(provider, site_key, secret, address, false).map(Some)
    }

    /// With another address, for tests against a local stand-in.
    pub fn at(
        provider: &'static str,
        site_key: String,
        secret: String,
        address: &str,
        allow_private: bool,
    ) -> Result<Self, String> {
        let host = url::Url::parse(address)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .ok_or("invalid captcha address")?;
        Ok(Self {
            provider,
            site_key,
            secret: Zeroizing::new(secret),
            address: address.to_string(),
            outbound: Outbound::new(vec![host], allow_private)?,
        })
    }

    /// Whether the answer is good and was made on `host` for `action`. The visitor's address is not passed on.
    pub async fn accepts(
        &self,
        answer: &str,
        action: &str,
        host: &str,
    ) -> Result<bool, ProviderError> {
        #[derive(Deserialize)]
        struct Verdict {
            #[serde(default)]
            success: bool,
            hostname: Option<String>,
            action: Option<String>,
        }
        if answer.is_empty() || answer.len() > MAX_ANSWER_LENGTH {
            return Ok(false);
        }
        let request = self.outbound.post(&self.address)?.form(&[
            ("secret", self.secret.as_str()),
            ("response", answer),
            ("sitekey", &self.site_key),
        ]);
        let (_, body) = send(request).await?;
        let verdict: Verdict = serde_json::from_slice(&body)
            .map_err(|_| ProviderError::Unavailable("answer_malformed"))?;
        Ok(verdict.success
            && verdict.hostname.as_deref() == Some(host)
            && verdict.action.as_deref() == Some(action))
    }
}
