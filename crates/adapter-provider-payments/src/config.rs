//! Which gateways are switched on.
//!
//! A gateway without credentials is off. One with some of its settings
//! missing or wrong is off too, and says which, so that admin can show it.

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;

use crate::adyen::{AdyenConfig, AdyenGateway};
use crate::http::Endpoint;
use crate::mollie::MollieGateway;
use crate::paypal::PayPalGateway;
use crate::stripe::StripeGateway;
use crate::{Mode, PaymentGateway, Provider, Secret};

/// Why a gateway is not available. Safe to show in admin: it names settings,
/// never their values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Off {
    /// No setting of this gateway is present.
    NotConfigured,
    /// Some settings are present, these are missing.
    Missing(Vec<&'static str>),
    /// A `NAME_FILE` setting points to a file that cannot be read.
    Unreadable(&'static str),
    /// A setting is present but unusable.
    Invalid(&'static str),
    /// Live credentials are present, but `PAYMENTS_LIVE_ENABLED` is not `true`.
    LiveNotEnabled,
}

/// All gateways, each on or off with a reason.
#[derive(Debug, Clone)]
pub struct Gateways {
    states: BTreeMap<Provider, Result<Arc<dyn PaymentGateway>, Off>>,
    funding: Option<Arc<StripeGateway>>,
}

impl Gateways {
    /// Reads the settings through `setting`. Use [`environment_setting`] in a
    /// service.
    ///
    /// `environment` is `platform_auth::runtime_environment()`. Every name
    /// that is not a development one counts as production.
    pub fn from_settings(
        setting: impl Fn(&str) -> io::Result<Option<String>>,
        environment: &str,
    ) -> Self {
        let read = |name: &'static str| -> io::Result<Option<String>> {
            Ok(setting(name)?
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()))
        };
        let live_enabled =
            matches!(read("PAYMENTS_LIVE_ENABLED"), Ok(Some(value)) if value == "true");
        let states = Provider::ALL
            .into_iter()
            .map(|provider| {
                let state = Settings {
                    read: &read,
                    environment,
                }
                .build(provider)
                .and_then(|gateway| {
                    if gateway.mode() == Mode::Live && !live_enabled {
                        Err(Off::LiveNotEnabled)
                    } else {
                        Ok(gateway)
                    }
                });
                (provider, state)
            })
            .collect();
        // The billing endpoint is independent of the consumable pack endpoint.
        // Missing or malformed funding settings cannot turn pack sales on or off.
        let settings = Settings {
            read: &read,
            environment,
        };
        let funding = settings
            .funding()
            .ok()
            .filter(|g| g.mode() == Mode::Test || live_enabled)
            .map(Arc::new);
        Self { states, funding }
    }

    pub fn funding(&self) -> Option<&StripeGateway> {
        self.funding.as_deref()
    }

    pub fn get(&self, provider: Provider) -> Result<&Arc<dyn PaymentGateway>, &Off> {
        self.states
            .get(&provider)
            .map_or(Err(&Off::NotConfigured), Result::as_ref)
    }

    /// The gateways that can be offered to a buyer.
    pub fn available(&self) -> impl Iterator<Item = &Arc<dyn PaymentGateway>> {
        self.states.values().filter_map(|state| state.as_ref().ok())
    }
}

/// Reads `NAME`, or the file that `NAME_FILE` points to.
pub fn environment_setting(name: &str) -> io::Result<Option<String>> {
    match (std::env::var(name), std::env::var(format!("{name}_FILE"))) {
        (Ok(value), _) if !value.trim().is_empty() => Ok(Some(value)),
        (_, Ok(path)) if !path.trim().is_empty() => std::fs::read_to_string(path).map(Some),
        _ => Ok(None),
    }
}

struct Settings<'a> {
    read: &'a dyn Fn(&'static str) -> io::Result<Option<String>>,
    environment: &'a str,
}

impl Settings<'_> {
    fn funding(&self) -> Result<StripeGateway, Off> {
        let [key, secrets] = self.all(["STRIPE_SECRET_KEY", "STRIPE_FUNDING_WEBHOOK_SECRET"])?;
        let secrets = one_or_two(&secrets)?;
        if let Some(pack) = self.get("STRIPE_WEBHOOK_SECRETS")? {
            if pack
                .split(',')
                .any(|s| secrets.iter().any(|key| key == s.trim()))
            {
                return Err(Off::Invalid("use a separate Stripe endpoint for funding"));
            }
        }
        StripeGateway::new(
            &Secret::new(key),
            secrets.into_iter().map(Secret::new).collect(),
            self.get("STRIPE_CHECKOUT_DOMAIN")?,
            self.test_endpoint("STRIPE_TEST_BASE_URL")?,
        )
        .map_err(Off::Invalid)
    }
    fn get(&self, name: &'static str) -> Result<Option<String>, Off> {
        (self.read)(name).map_err(|_| Off::Unreadable(name))
    }

    /// The values of `names`, or what is missing.
    fn all<const N: usize>(&self, names: [&'static str; N]) -> Result<[String; N], Off> {
        let mut values = names.map(|name| (name, None));
        for (name, value) in &mut values {
            *value = self.get(name)?;
        }
        let missing: Vec<_> = values
            .iter()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| *name)
            .collect();
        if missing.len() == N {
            Err(Off::NotConfigured)
        } else if missing.is_empty() {
            Ok(values.map(|(_, value)| value.unwrap_or_default()))
        } else {
            Err(Off::Missing(missing))
        }
    }

    fn test_endpoint(&self, name: &'static str) -> Result<Option<Endpoint>, Off> {
        self.get(name)?
            .map(|base| Endpoint::test_override(&base, self.environment))
            .transpose()
            .map_err(Off::Invalid)
    }

    fn mode(&self, name: &'static str) -> Result<Mode, Off> {
        match self.get(name)?.as_deref() {
            None | Some("test") => Ok(Mode::Test),
            Some("live") => Ok(Mode::Live),
            Some(_) => Err(Off::Invalid("the mode must be test or live")),
        }
    }

    fn build(&self, provider: Provider) -> Result<Arc<dyn PaymentGateway>, Off> {
        Ok(match provider {
            Provider::Stripe => {
                let [key, secrets] = self.all(["STRIPE_SECRET_KEY", "STRIPE_WEBHOOK_SECRETS"])?;
                let gateway = StripeGateway::new(
                    &Secret::new(key),
                    one_or_two(&secrets)?.into_iter().map(Secret::new).collect(),
                    self.get("STRIPE_CHECKOUT_DOMAIN")?,
                    self.test_endpoint("STRIPE_TEST_BASE_URL")?,
                );
                Arc::new(gateway.map_err(Off::Invalid)?)
            }
            Provider::PayPal => {
                let [client, secret, webhooks] = self.all([
                    "PAYPAL_CLIENT_ID",
                    "PAYPAL_CLIENT_SECRET",
                    "PAYPAL_WEBHOOK_IDS",
                ])?;
                let gateway = PayPalGateway::new(
                    self.mode("PAYPAL_MODE")?,
                    &client,
                    &Secret::new(secret),
                    one_or_two(&webhooks)?,
                    self.test_endpoint("PAYPAL_TEST_BASE_URL")?,
                );
                Arc::new(gateway.map_err(Off::Invalid)?)
            }
            Provider::Adyen => {
                let [key, merchant_account, hmac_keys] =
                    self.all(["ADYEN_API_KEY", "ADYEN_MERCHANT_ACCOUNT", "ADYEN_HMAC_KEYS"])?;
                let webhook_login =
                    match self.all(["ADYEN_WEBHOOK_USERNAME", "ADYEN_WEBHOOK_PASSWORD"]) {
                        Ok([user, password]) => Some(Secret::new(format!("{user}:{password}"))),
                        Err(Off::NotConfigured) => None,
                        Err(off) => return Err(off),
                    };
                let gateway = AdyenGateway::new(AdyenConfig {
                    mode: self.mode("ADYEN_MODE")?,
                    live_prefix: self.get("ADYEN_LIVE_URL_PREFIX")?.as_deref(),
                    api_key: &Secret::new(key),
                    merchant_account,
                    hmac_keys: one_or_two(&hmac_keys)?
                        .into_iter()
                        .map(Secret::new)
                        .collect(),
                    webhook_login,
                    report_api_key: self.get("ADYEN_REPORT_API_KEY")?.map(Secret::new),
                    test_endpoint: self.test_endpoint("ADYEN_TEST_BASE_URL")?,
                });
                Arc::new(gateway.map_err(Off::Invalid)?)
            }
            Provider::Mollie => {
                let [key] = self.all(["MOLLIE_API_KEY"])?;
                let gateway = MollieGateway::new(
                    &Secret::new(key),
                    self.test_endpoint("MOLLIE_TEST_BASE_URL")?,
                );
                Arc::new(gateway.map_err(Off::Invalid)?)
            }
        })
    }
}

/// `new` or `new,old`, for changing a key without losing notices.
fn one_or_two(list: &str) -> Result<Vec<String>, Off> {
    let values: Vec<String> = list
        .split(',')
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .collect();
    if (1..=2).contains(&values.len()) {
        Ok(values)
    } else {
        Err(Off::Invalid(
            "a webhook setting takes one value, or two with a comma",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gateways(settings: &[(&str, &str)], environment: &str) -> Gateways {
        Gateways::from_settings(
            |name| {
                Ok(settings
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned()))
            },
            environment,
        )
    }

    fn off(gateways: &Gateways, provider: Provider) -> Off {
        gateways.get(provider).err().cloned().expect("must be off")
    }

    const STRIPE_LIVE: [(&str, &str); 2] = [
        ("STRIPE_SECRET_KEY", "sk_live_x"),
        ("STRIPE_WEBHOOK_SECRETS", "whsec_x"),
    ];

    #[test]
    fn everything_is_off_without_credentials() {
        let gateways = gateways(&[("STRIPE_SECRET_KEY", "  ")], "production");
        assert_eq!(gateways.available().count(), 0);
        for provider in Provider::ALL {
            assert_eq!(off(&gateways, provider), Off::NotConfigured);
        }
    }

    #[test]
    fn incomplete_or_wrong_settings_name_the_setting_only() {
        let gateways = gateways(
            &[
                ("STRIPE_SECRET_KEY", "sk_test_hidden"),
                ("PAYPAL_CLIENT_ID", "c"),
                ("PAYPAL_CLIENT_SECRET", "hidden"),
                ("PAYPAL_WEBHOOK_IDS", "A,B,C"),
                ("MOLLIE_API_KEY", "hidden"),
            ],
            "production",
        );
        assert_eq!(
            off(&gateways, Provider::Stripe),
            Off::Missing(vec!["STRIPE_WEBHOOK_SECRETS"])
        );
        assert!(matches!(off(&gateways, Provider::PayPal), Off::Invalid(_)));
        assert!(matches!(off(&gateways, Provider::Mollie), Off::Invalid(_)));
        assert!(!format!("{gateways:?}").contains("hidden"));
    }

    #[test]
    fn an_unreadable_secret_file_is_reported() {
        let gateways = Gateways::from_settings(
            |name| match name {
                "MOLLIE_API_KEY" => Err(io::ErrorKind::PermissionDenied.into()),
                _ => Ok(None),
            },
            "production",
        );
        assert_eq!(
            off(&gateways, Provider::Mollie),
            Off::Unreadable("MOLLIE_API_KEY")
        );
        assert_eq!(off(&gateways, Provider::Stripe), Off::NotConfigured);
    }

    #[test]
    fn live_keys_need_an_explicit_switch() {
        let blocked = gateways(&STRIPE_LIVE, "production");
        assert_eq!(off(&blocked, Provider::Stripe), Off::LiveNotEnabled);
        let mut settings = STRIPE_LIVE.to_vec();
        settings.push(("PAYMENTS_LIVE_ENABLED", "true"));
        let open = gateways(&settings, "production");
        assert_eq!(open.get(Provider::Stripe).unwrap().mode(), Mode::Live);
    }

    #[test]
    fn a_test_address_is_refused_in_production_and_for_live_keys() {
        let settings = [
            ("MOLLIE_API_KEY", "test_x"),
            ("MOLLIE_TEST_BASE_URL", "http://127.0.0.1:1"),
        ];
        assert!(gateways(&settings, "test").get(Provider::Mollie).is_ok());
        for environment in ["production", "staging", "typo"] {
            assert!(matches!(
                off(&gateways(&settings, environment), Provider::Mollie),
                Off::Invalid(_)
            ));
        }
        let live = [
            ("MOLLIE_API_KEY", "live_x"),
            ("MOLLIE_TEST_BASE_URL", "http://127.0.0.1:1"),
            ("PAYMENTS_LIVE_ENABLED", "true"),
        ];
        assert!(matches!(
            off(&gateways(&live, "test"), Provider::Mollie),
            Off::Invalid(_)
        ));
    }

    #[test]
    fn debug_output_contains_no_credentials() {
        let all = gateways(
            &[
                ("STRIPE_SECRET_KEY", "sk_test_hidden"),
                ("STRIPE_WEBHOOK_SECRETS", "whsec_hidden"),
                ("PAYPAL_CLIENT_ID", "hidden"),
                ("PAYPAL_CLIENT_SECRET", "hidden"),
                ("PAYPAL_WEBHOOK_IDS", "WEBHOOK1"),
                ("ADYEN_API_KEY", "hidden"),
                ("ADYEN_REPORT_API_KEY", "hidden"),
                ("ADYEN_MERCHANT_ACCOUNT", "Shop"),
                ("ADYEN_HMAC_KEYS", &"ab".repeat(32)),
                ("ADYEN_WEBHOOK_USERNAME", "hidden"),
                ("ADYEN_WEBHOOK_PASSWORD", "hidden"),
                ("MOLLIE_API_KEY", "test_hidden"),
            ],
            "production",
        );
        assert_eq!(all.available().count(), 4);
        let text = format!("{all:?}");
        assert!(!text.contains("hidden"), "{text}");
        assert!(
            !text.contains("abab") && !text.contains("171, 171"),
            "{text}"
        );
    }
}
