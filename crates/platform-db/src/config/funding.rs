//! Global, public projection of the funding controls. Parse the same snapshot
//! after every admin edit and at checkout, never trust an amount from the UI.
use super::{BTreeMap, Database, GenericClient, SettingsError};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FundingSettings {
    pub profile: String,
    pub donation_enabled: bool,
    pub suggested_cents: Vec<i64>,
    pub allow_custom: bool,
    pub monthly_enabled: bool,
    pub title: String,
    pub message: String,
    pub starts_at: Option<i64>,
    pub ends_at: Option<i64>,
    pub top: bool,
    pub bottom: bool,
    pub overview: bool,
    pub membership_mode: String,
    pub membership_cents: i64,
    pub links: Vec<FundingLink>,
    pub currencies: Vec<String>,
    #[serde(skip)]
    rates: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FundingLink {
    pub label: String,
    pub url: String,
}

impl Database {
    pub async fn funding_settings(&self) -> Result<FundingSettings, SettingsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| SettingsError::Database(e.to_string()))?;
        load(&**client).await
    }
}

pub(crate) async fn load<C: GenericClient + Sync>(
    client: &C,
) -> Result<FundingSettings, SettingsError> {
    let values = client
        .query(
            "SELECT parameter_key, current_value FROM config_parameters
        WHERE parameter_key LIKE 'funding.%' AND retired_at IS NULL AND NOT is_secret",
            &[],
        )
        .await
        .map_err(|e| SettingsError::Database(e.to_string()))?
        .into_iter()
        .map(|row| (row.get::<_, String>(0), row.get::<_, String>(1)))
        .collect();
    decode(&values)
}

fn invalid(key: &str) -> SettingsError {
    SettingsError::Invalid(format!("funding.{key}"))
}

fn amount(raw: &str) -> Option<i64> {
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<i64>()
        .ok()
        .filter(|n| (100..=100_000).contains(n))
}

const CURRENCIES: [&str; 12] = [
    "EUR", "USD", "GBP", "CAD", "AUD", "NZD", "CHF", "BRL", "SEK", "NOK", "DKK", "PLN",
];

// Multipliers are fixed prices chosen by the operator. Integer ten-thousandths
// keep all arithmetic exact up to the single rounding step at checkout.
fn rate(raw: &str) -> Option<i64> {
    let (whole, part) = match raw.split_once('.') {
        Some((_, "")) => return None,
        Some(pair) => pair,
        None => (raw, ""),
    };
    if whole.is_empty()
        || part.len() > 4
        || !whole
            .bytes()
            .chain(part.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    format!("{whole}{part:0<4}")
        .parse::<i64>()
        .ok()
        .filter(|n| (100..=1_000_000).contains(n))
}

impl FundingSettings {
    /// Suggested amounts and monthly membership price in local minor units.
    pub fn prices(&self, currency: &str) -> Option<(Vec<i64>, i64)> {
        if !self.currencies.iter().any(|c| c == currency) {
            return None;
        }
        let multiplier = *self.rates.get(currency)?;
        let convert = |base: i64| {
            let cents = (base * multiplier + 5_000) / 10_000;
            (100..=100_000).contains(&cents).then_some(cents)
        };
        let mut suggestions = Vec::new();
        for base in &self.suggested_cents {
            let cents = convert(*base)?;
            if suggestions.contains(&cents) {
                return None;
            }
            suggestions.push(cents);
        }
        Some((suggestions, convert(self.membership_cents)?))
    }
}

fn decode(values: &BTreeMap<String, String>) -> Result<FundingSettings, SettingsError> {
    let get = |key: &str| {
        values
            .get(&format!("funding.{key}"))
            .map(String::as_str)
            .ok_or_else(|| invalid(key))
    };
    let flag = |key: &str| get(key)?.parse::<bool>().map_err(|_| invalid(key));
    let time = |key: &str| match get(key)? {
        "" => Ok(None),
        s => s
            .parse::<i64>()
            .ok()
            .filter(|n| (0..=253_402_300_799).contains(n))
            .map(Some)
            .ok_or_else(|| invalid(key)),
    };
    let starts_at = time("starts_at")?;
    let ends_at = time("ends_at")?;
    if matches!((starts_at,ends_at), (Some(start),Some(end)) if start >= end) {
        return Err(invalid("ends_at"));
    }
    let profile = get("profile")?;
    if !matches!(profile, "standard" | "personal" | "nonprofit") {
        return Err(invalid("profile"));
    }
    let membership_mode = get("membership_mode")?;
    if !matches!(membership_mode, "off" | "optional" | "required") {
        return Err(invalid("membership_mode"));
    }
    let mut suggested_cents = Vec::new();
    for raw in get("suggested_cents")?.split(',') {
        let cents = amount(raw.trim()).ok_or_else(|| invalid("suggested_cents"))?;
        if suggested_cents.len() >= 8 || suggested_cents.contains(&cents) {
            return Err(invalid("suggested_cents"));
        }
        suggested_cents.push(cents);
    }
    let plain = |key: &str, max: usize| {
        let raw = get(key)?;
        if raw.chars().count() > max
            || raw
                .chars()
                .any(|c| c.is_control() && !(key == "message" && c == '\n'))
            || (!raw.is_empty() && game_messaging::check_player_text(raw).is_err())
        {
            return Err(invalid(key));
        }
        Ok(raw.to_owned())
    };
    let mut links = Vec::new();
    for row in get("links")?.lines().filter(|line| !line.trim().is_empty()) {
        let (label, url) = row.split_once('|').ok_or_else(|| invalid("links"))?;
        let (label, url) = (label.trim(), url.trim());
        if links.len() >= 8
            || !(1..=60).contains(&label.chars().count())
            || label.chars().any(char::is_control)
            || game_messaging::check_player_text(label).is_err()
            || !support_url(url)
        {
            return Err(invalid("links"));
        }
        links.push(FundingLink {
            label: label.to_owned(),
            url: url.to_owned(),
        });
    }
    let mut currencies = vec!["EUR".to_string()];
    let mut rates = BTreeMap::from([("EUR".to_string(), 10_000)]);
    let rules = get("price_rates")?;
    if !rules.is_empty() {
        for entry in rules.split(',') {
            let (code, raw) = entry
                .split_once('=')
                .ok_or_else(|| invalid("price_rates"))?;
            let code = code.trim();
            let value = rate(raw.trim()).ok_or_else(|| invalid("price_rates"))?;
            if !CURRENCIES.contains(&code) || rates.insert(code.to_string(), value).is_some() {
                return Err(invalid("price_rates"));
            }
        }
    }
    let mut seen_eur = false;
    for code in get("currencies")?.split(',').map(str::trim) {
        if code == "EUR" && !seen_eur {
            seen_eur = true;
            continue;
        }
        if !rates.contains_key(code) || currencies.iter().any(|c| c == code) {
            return Err(invalid("currencies"));
        }
        currencies.push(code.to_string());
    }
    let settings = FundingSettings {
        currencies,
        rates,
        profile: profile.to_owned(),
        donation_enabled: flag("donation_enabled")?,
        suggested_cents,
        allow_custom: flag("allow_custom")?,
        monthly_enabled: flag("monthly_enabled")?,
        title: plain("title", 100)?,
        message: plain("message", 500)?,
        starts_at,
        ends_at,
        top: flag("top")?,
        bottom: flag("bottom")?,
        overview: flag("overview")?,
        membership_mode: membership_mode.to_owned(),
        membership_cents: amount(get("membership_cents")?)
            .ok_or_else(|| invalid("membership_cents"))?,
        links,
    };
    if settings
        .currencies
        .iter()
        .any(|code| settings.prices(code).is_none())
    {
        return Err(invalid("price_rates"));
    }
    Ok(settings)
}

// Only known provider profile/payment paths. No arbitrary redirect parameters,
// encoded separators, credentials, fragments, dot segments or non-default ports.
fn support_url(url: &str) -> bool {
    let Some(host) = crate::https_host(url) else {
        return false;
    };
    if url.len() > 512 {
        return false;
    }
    let Some(path) = url[8 + host.len()..].strip_prefix('/') else {
        return false;
    };
    let slug = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    };
    let path = path.strip_suffix('/').unwrap_or(path);
    match host.strip_prefix("www.").unwrap_or(host) {
        "github.com" => path.strip_prefix("sponsors/").is_some_and(slug),
        "paypal.com" => path
            .strip_prefix("donate?hosted_button_id=")
            .is_some_and(slug),
        "gofundme.com" => path.strip_prefix("f/").is_some_and(slug),
        "liberapay.com" => slug(path.strip_suffix("/donate").unwrap_or(path)),
        "patreon.com" => slug(path.strip_prefix("c/").unwrap_or(path)),
        "buymeacoffee.com"
        | "ko-fi.com"
        | "paypal.me"
        | "opencollective.com"
        | "buy.stripe.com"
        | "paymentlink.mollie.com" => slug(path),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn price_multipliers_are_fixed_and_bounded() {
        for (raw, expected) in [
            ("1.10", 11000),
            ("0.85", 8500),
            ("100", 1000000),
            ("0.01", 100),
            ("0.1234", 1234),
        ] {
            assert_eq!(rate(raw), Some(expected));
        }
        for raw in ["-1", "1.00001", "1e3", "0.0099", "100.01", "NaN", ""] {
            assert_eq!(rate(raw), None);
        }
    }

    #[test]
    fn only_dedicated_support_links_are_allowed() {
        for url in [
            "https://ko-fi.com/orchid",
            "https://www.paypal.com/donate?hosted_button_id=ABC123",
            "https://github.com/sponsors/orchid",
            "https://buy.stripe.com/abc_123",
        ] {
            assert!(support_url(url), "{url}");
        }
        for url in [
            "http://ko-fi.com/orchid",
            "https://ko-fi.com.example.org/test",
            "https://github.com/sponsors/../login",
            "https://github.com/org",
            "https://ko-fi.com/redirect?url=https://example.com",
            "https://ko-fi.com@evil.com/support",
            "https://ko-fi.com/%2f%2fother",
            "https://www.paypal.com/donate?hosted_button_id=ABC&return=evil",
        ] {
            assert!(!support_url(url), "{url}");
        }
    }
}
