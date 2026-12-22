//! Collects every log line of every library at the most talkative level while
//! payments succeed and fail, and looks for things that must not be there.

mod common;

use std::sync::Mutex;

use adapter_provider_payments::fake::{FakeAdyen, FakeMollie, FakePayPal, FakeStripe, Fault};
use adapter_provider_payments::*;
use common::*;

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Collector;

impl log::Log for Collector {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        LINES
            .lock()
            .unwrap()
            .push(format!("{} {}", record.target(), record.args()));
    }

    fn flush(&self) {}
}

#[tokio::test]
async fn logs_errors_and_debug_output_contain_no_secrets() {
    log::set_logger(&Collector).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    let stripe = FakeStripe::run().await;
    let paypal = FakePayPal::run().await;
    let adyen = FakeAdyen::run().await;
    let mollie = FakeMollie::run().await;
    let mut settings = stripe.settings();
    settings.extend(paypal.settings());
    settings.extend(adyen.settings());
    settings.extend(mollie.settings());

    let mut text = String::new();
    for provider in Provider::ALL {
        let gateway = gateway(provider, &settings);
        let mut record = open(&*gateway, "u1-order", money(999, "EUR")).await;
        refresh(&*gateway, &mut record).await;
        text += &format!("{gateway:?} {record:?}");
        text += &serde_json::to_string(&record).unwrap();

        // The fakes put a buyer's address into orders and error texts.
        match provider {
            Provider::Stripe => stripe.fail_next([Fault::Refuse(400)]),
            Provider::PayPal => paypal.fail_next([Fault::Refuse(400)]),
            Provider::Adyen => adyen.fail_next([Fault::Refuse(400)]),
            Provider::Mollie => mollie.fail_next([Fault::Refuse(400)]),
        }
        let error = gateway.refresh(&record).await.unwrap_err();
        text += &format!("{error} {error:?}");

        // Wrong credentials.
        let wrong: Vec<_> = settings
            .iter()
            .map(|(name, value)| {
                let secret = name.ends_with("_KEY") || name.ends_with("CLIENT_SECRET");
                let suffix = if secret { "_wrong" } else { "" };
                (name.clone(), format!("{value}{suffix}"))
            })
            .collect();
        let refused = common::gateway(provider, &wrong);
        let error = refused.refresh(&record).await.unwrap_err();
        assert_eq!(error, PaymentError::CredentialsRejected(provider));
        text += &format!("{error} {error:?} {refused:?}");

        let request = request("u1-debug", money(999, "EUR"));
        let checkout = gateway.create_checkout(&request).await.unwrap();
        text += &format!("{checkout:?}");
    }

    let lines = LINES.lock().unwrap().join("\n");
    assert!(!lines.is_empty(), "the collector must see something");
    text += &lines;
    for secret in [
        "sk_test_fake",
        "whsec_",
        "fake_client_secret",
        "fake_access_token",
        "fake_adyen_key",
        "test_fake_key",
        "1111111111111111",
        "fake-password",
        "buyer@example.com",
    ] {
        assert!(!text.contains(secret), "{secret} was found");
    }
}
