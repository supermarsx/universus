//! The sign-in providers this server offers, from its settings.

use std::sync::{Arc, OnceLock};

use adapter_provider_oidc::{host_of, Captcha, Provider, ProviderConfig};

#[derive(Clone, Debug)]
pub struct SignInProviders(Arc<Offered>);

#[derive(Debug, Default)]
struct Offered {
    providers: Vec<Provider>,
    captcha: Option<Captcha>,
    /// Public address of the player site. Set if there is anything to use it.
    site: String,
    site_host: String,
}

impl SignInProviders {
    pub fn none() -> Self {
        Self(Arc::default())
    }

    pub fn new(
        configs: Vec<ProviderConfig>,
        captcha: Option<Captcha>,
        site: &str,
    ) -> Result<Self, String> {
        Ok(Self(Arc::new(Offered {
            providers: configs
                .into_iter()
                .map(Provider::new)
                .collect::<Result<_, _>>()?,
            captcha,
            site: site.to_string(),
            site_host: host_of(site).unwrap_or_default(),
        })))
    }

    pub fn from_environment() -> Result<Self, String> {
        let variable = |name: &str| std::env::var(name).ok();
        let configs = ProviderConfig::all(variable)?;
        let captcha = Captcha::from_settings(variable)?;
        if configs.is_empty() && captcha.is_none() {
            return Ok(Self::none());
        }
        Self::new(configs, captcha, &platform_auth::public_site_url()?)
    }

    /// Those of the settings, once per process, with what they have learned
    /// about the providers. Startup has refused wrong settings before.
    pub fn shared() -> Self {
        static SHARED: OnceLock<SignInProviders> = OnceLock::new();
        SHARED
            .get_or_init(|| {
                Self::from_environment().unwrap_or_else(|error| {
                    tracing::error!(%error, "sign-in providers are off");
                    Self::none()
                })
            })
            .clone()
    }

    pub fn all(&self) -> &[Provider] {
        &self.0.providers
    }

    pub fn get(&self, id: &str) -> Option<&Provider> {
        self.all()
            .iter()
            .find(|provider| provider.config().id == id)
    }

    pub fn captcha(&self) -> Option<&Captcha> {
        self.0.captcha.as_ref()
    }

    pub fn site_host(&self) -> &str {
        &self.0.site_host
    }

    /// Where a provider sends the browser. Must be registered there exactly.
    pub fn return_address(&self, id: &str) -> String {
        format!("{}/oauth/callback/{id}", self.0.site)
    }
}
