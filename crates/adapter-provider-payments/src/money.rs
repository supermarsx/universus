//! Amounts as integers, and what each gateway expects on the wire.
//!
//! An amount is always held in the minor unit that ISO 4217 gives the
//! currency. Some gateways count some currencies differently: Stripe wants
//! Icelandic króna times 100, Adyen wants rupiah without decimals. The tables
//! here come from each gateway's currency page and are applied only when a
//! number crosses the wire. A currency that a gateway does not list is refused.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{PaymentError, Provider};

const NO_DECIMALS: &str = "BIF CLP DJF GNF ISK JPY KMF KRW PYG RWF UGX VND VUV XAF XOF XPF";
const TWO_DECIMALS: &str = "AED ALL AMD AOA ARS AUD AWG AZN BAM BBD BDT BMD BND BOB BRL BSD BWP \
    BYN BZD CAD CDF CHF CNY COP CRC CUP CVE CZK DKK DOP DZD EGP ETB EUR FJD FKP GBP GEL GHS GIP \
    GMD GTQ GYD HKD HNL HTG HUF IDR ILS INR JMD KES KGS KHR KYD KZT LAK LBP LKR LRD LSL MAD MDL \
    MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK NPR NZD PAB PEN PGK PHP PKR \
    PLN QAR RON RSD RUB SAR SBD SCR SEK SGD SHP SLE SOS SRD STN SVC SZL THB TJS TOP TRY TTD TWD \
    TZS UAH USD UYU UZS WST XCD XCG YER ZAR ZMW";
const THREE_DECIMALS: &str = "BHD IQD JOD KWD LYD OMR TND";

/// docs.stripe.com/currencies, presentment currencies. It lists no currency
/// with three decimals.
const STRIPE: &str = "AED ALL AMD AUD AWG AZN BAM BBD BDT BIF BMD BND BSD BWP BYN BZD CAD CDF CHF \
    CLP CNY CZK DJF DKK DOP DZD EGP ETB EUR FJD GBP GEL GIP GMD GNF GYD HKD HTG HUF IDR ILS INR \
    ISK JMD JPY KES KGS KHR KMF KRW KYD KZT LBP LKR LRD LSL MAD MDL MGA MKD MMK MNT MOP MVR MWK \
    MXN MYR MZN NAD NGN NOK NPR NZD PGK PHP PKR PLN PYG QAR RON RSD RUB RWF SAR SBD SCR SEK SGD \
    SLE SOS SZL THB TJS TOP TRY TTD TWD TZS UAH UGX USD UZS VND VUV WST XAF XCD XCG XOF XPF YER \
    ZAR ZMW";
/// developer.paypal.com/reference/currency-codes.
const PAYPAL: &str = "AUD BRL CAD CHF CNY CZK DKK EUR GBP HKD HUF ILS JPY MXN MYR NOK NZD PHP PLN \
    SEK SGD THB TWD USD";
/// docs.mollie.com/docs/multicurrency.
const MOLLIE: &str = "AED AUD BRL CAD CHF CZK DKK EUR GBP HKD HUF ILS ISK JPY MXN MYR NOK NZD PHP \
    PLN RON RUB SEK SGD THB TWD UAH USD ZAR";
/// docs.adyen.com/development-resources/currency-codes lists every currency
/// known here except these.
const NOT_ADYEN: &str = "BIF CDF LBP LRD LSL MGA TJS";

const LARGEST_AMOUNT: i64 = 99_999_999_999;

fn listed(list: &str, code: &str) -> bool {
    list.split_ascii_whitespace().any(|entry| entry == code)
}

/// An ISO 4217 currency this crate knows the decimals of.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Currency([u8; 3]);

impl Currency {
    pub fn code(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("???")
    }

    /// Decimals of the minor unit in ISO 4217: 2 for EUR, 0 for JPY, 3 for KWD.
    pub fn decimals(&self) -> u32 {
        if listed(NO_DECIMALS, self.code()) {
            0
        } else if listed(THREE_DECIMALS, self.code()) {
            3
        } else {
            2
        }
    }

    /// Decimals this gateway uses for the currency, or `None` if it does not
    /// take the currency.
    fn wire_decimals(&self, provider: Provider) -> Option<u32> {
        let code = self.code();
        let supported = match provider {
            Provider::Stripe => listed(STRIPE, code),
            Provider::PayPal => listed(PAYPAL, code),
            Provider::Mollie => listed(MOLLIE, code),
            Provider::Adyen => !listed(NOT_ADYEN, code),
        };
        if !supported {
            return None;
        }
        Some(match (provider, code) {
            (Provider::Stripe, "ISK" | "UGX") => 2,
            (Provider::Stripe, "MGA") => 0,
            (Provider::PayPal, "HUF" | "TWD") => 0,
            (Provider::Adyen, "CLP" | "ISK") => 2,
            (Provider::Adyen, "CVE" | "IDR") => 0,
            _ => self.decimals(),
        })
    }
}

impl FromStr for Currency {
    type Err = PaymentError;

    /// Accepts upper and lower case, because Stripe writes lower case.
    fn from_str(code: &str) -> Result<Self, Self::Err> {
        let upper = code.to_ascii_uppercase();
        if ![NO_DECIMALS, TWO_DECIMALS, THREE_DECIMALS]
            .iter()
            .any(|list| listed(list, &upper))
        {
            return Err(PaymentError::UnsupportedCurrency);
        }
        <[u8; 3]>::try_from(upper.as_bytes())
            .map(Self)
            .map_err(|_| PaymentError::UnsupportedCurrency)
    }
}

impl TryFrom<String> for Currency {
    type Error = PaymentError;

    fn try_from(code: String) -> Result<Self, Self::Error> {
        code.parse()
    }
}

impl From<Currency> for String {
    fn from(currency: Currency) -> Self {
        currency.code().to_owned()
    }
}

impl fmt::Debug for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// An amount in the currency's ISO 4217 minor unit. Never a float.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Money {
    minor: i64,
    currency: Currency,
}

impl Money {
    /// `minor` must be positive.
    pub fn new(minor: i64, currency: Currency) -> Result<Self, PaymentError> {
        if !(1..=LARGEST_AMOUNT).contains(&minor) {
            return Err(PaymentError::InvalidRequest("amount out of range"));
        }
        Ok(Self { minor, currency })
    }

    pub(crate) fn clamped(minor: i64, currency: Currency) -> Self {
        Self {
            minor: minor.max(0),
            currency,
        }
    }

    pub fn minor(&self) -> i64 {
        self.minor
    }

    pub fn currency(&self) -> Currency {
        self.currency
    }

    /// The integer that Stripe and Adyen expect.
    pub(crate) fn to_wire_integer(self, provider: Provider) -> Result<i64, PaymentError> {
        let wire = self
            .currency
            .wire_decimals(provider)
            .ok_or(PaymentError::UnsupportedCurrency)?;
        let own = self.currency.decimals();
        if wire >= own {
            self.minor
                .checked_mul(10_i64.pow(wire - own))
                .ok_or(PaymentError::InvalidRequest("amount out of range"))
        } else {
            let factor = 10_i64.pow(own - wire);
            if self.minor % factor != 0 {
                return Err(PaymentError::InvalidRequest(
                    "the gateway takes no fractions of this currency",
                ));
            }
            Ok(self.minor / factor)
        }
    }

    pub(crate) fn from_wire_integer(
        provider: Provider,
        value: i64,
        code: &str,
    ) -> Result<Self, PaymentError> {
        let unexpected = |what| PaymentError::UnexpectedResponse { provider, what };
        let currency: Currency = code
            .parse()
            .map_err(|_| unexpected("an unknown currency"))?;
        let wire = currency
            .wire_decimals(provider)
            .ok_or_else(|| unexpected("a currency it does not list"))?;
        let own = currency.decimals();
        let minor = if own >= wire {
            value.checked_mul(10_i64.pow(own - wire))
        } else {
            let factor = 10_i64.pow(wire - own);
            (value % factor == 0).then_some(value / factor)
        }
        .filter(|minor| (0..=LARGEST_AMOUNT).contains(minor))
        .ok_or_else(|| unexpected("an impossible amount"))?;
        Ok(Self { minor, currency })
    }

    /// The decimal text that PayPal and Mollie expect, such as `10.00` or `500`.
    pub(crate) fn to_wire_decimal(self, provider: Provider) -> Result<String, PaymentError> {
        let integer = self.to_wire_integer(provider)?;
        let decimals = self
            .currency
            .wire_decimals(provider)
            .ok_or(PaymentError::UnsupportedCurrency)?;
        if decimals == 0 {
            return Ok(integer.to_string());
        }
        let factor = 10_i64.pow(decimals);
        Ok(format!(
            "{}.{:0width$}",
            integer / factor,
            integer % factor,
            width = decimals as usize
        ))
    }

    pub(crate) fn from_wire_decimal(
        provider: Provider,
        value: &str,
        code: &str,
    ) -> Result<Self, PaymentError> {
        let unexpected = |what| PaymentError::UnexpectedResponse { provider, what };
        let currency: Currency = code
            .parse()
            .map_err(|_| unexpected("an unknown currency"))?;
        let decimals = currency
            .wire_decimals(provider)
            .ok_or_else(|| unexpected("a currency it does not list"))?
            as usize;
        let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
        let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
        // Extra decimals are harmless only when they are zero (PayPal may
        // write 500.00 for yen).
        let (kept, extra) = fraction
            .split_at_checked(decimals)
            .unwrap_or((fraction, ""));
        if whole.is_empty()
            || !digits(whole)
            || !digits(fraction)
            || extra.bytes().any(|byte| byte != b'0')
        {
            return Err(unexpected("an impossible amount"));
        }
        let integer: i64 = format!("{whole}{kept:0<decimals$}")
            .parse()
            .map_err(|_| unexpected("an impossible amount"))?;
        Self::from_wire_integer(provider, integer, code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn money(minor: i64, code: &str) -> Money {
        Money::new(minor, code.parse().unwrap()).unwrap()
    }

    #[test]
    fn iso_decimals() {
        for (code, decimals) in [("EUR", 2), ("JPY", 0), ("KWD", 3), ("ISK", 0), ("IDR", 2)] {
            assert_eq!(code.parse::<Currency>().unwrap().decimals(), decimals);
        }
        assert!("XXX".parse::<Currency>().is_err());
        assert!("EU".parse::<Currency>().is_err());
        assert!("BIF CLP".parse::<Currency>().is_err());
    }

    #[test]
    fn integers_follow_each_gateways_own_rules() {
        for (provider, minor, code, wire) in [
            (Provider::Stripe, 1099, "EUR", 1099),
            (Provider::Stripe, 500, "JPY", 500),
            (Provider::Stripe, 5, "ISK", 500),
            (Provider::Stripe, 5, "UGX", 500),
            (Provider::Stripe, 500, "MGA", 5),
            (Provider::Adyen, 5, "ISK", 500),
            (Provider::Adyen, 5, "CLP", 500),
            (Provider::Adyen, 500, "IDR", 5),
            (Provider::Adyen, 1234, "KWD", 1234),
        ] {
            let amount = money(minor, code);
            assert_eq!(amount.to_wire_integer(provider), Ok(wire), "{code}");
            assert_eq!(Money::from_wire_integer(provider, wire, code), Ok(amount));
        }
    }

    #[test]
    fn decimals_follow_each_gateways_own_rules() {
        for (provider, minor, code, wire) in [
            (Provider::PayPal, 1005, "USD", "10.05"),
            (Provider::PayPal, 500, "JPY", "500"),
            (Provider::PayPal, 50_000, "HUF", "500"),
            (Provider::Mollie, 50_000, "HUF", "500.00"),
            (Provider::Mollie, 5, "ISK", "5"),
            (Provider::Mollie, 5, "EUR", "0.05"),
        ] {
            let amount = money(minor, code);
            assert_eq!(amount.to_wire_decimal(provider).as_deref(), Ok(wire));
            assert_eq!(Money::from_wire_decimal(provider, wire, code), Ok(amount));
        }
    }

    #[test]
    fn a_fraction_the_gateway_cannot_take_is_refused() {
        assert!(money(50_050, "HUF")
            .to_wire_decimal(Provider::PayPal)
            .is_err());
        assert!(money(150, "IDR").to_wire_integer(Provider::Adyen).is_err());
        assert!(Money::from_wire_integer(Provider::Stripe, 550, "ISK").is_err());
    }

    #[test]
    fn unlisted_currencies_are_refused() {
        for (provider, code) in [
            (Provider::Stripe, "KWD"),
            (Provider::PayPal, "KWD"),
            (Provider::Mollie, "KWD"),
            (Provider::Adyen, "MGA"),
        ] {
            assert_eq!(
                money(1000, code).to_wire_integer(provider),
                Err(PaymentError::UnsupportedCurrency)
            );
        }
    }

    #[test]
    fn odd_decimal_text_is_refused() {
        for bad in [
            "", ".50", "-1.00", "1.005", "1e3", "1,00", "+1", " 1", "1.0.0",
        ] {
            assert!(
                Money::from_wire_decimal(Provider::PayPal, bad, "USD").is_err(),
                "{bad}"
            );
        }
        let short = Money::from_wire_decimal(Provider::PayPal, "10.9", "USD").unwrap();
        assert_eq!(short.minor(), 1090);
        let long = Money::from_wire_decimal(Provider::PayPal, "500.00", "JPY").unwrap();
        assert_eq!(long.minor(), 500);
    }

    #[test]
    fn amounts_must_be_positive_and_sane() {
        let euro = "EUR".parse().unwrap();
        assert!(Money::new(0, euro).is_err());
        assert!(Money::new(-1, euro).is_err());
        assert!(Money::new(i64::MAX, euro).is_err());
    }
}
