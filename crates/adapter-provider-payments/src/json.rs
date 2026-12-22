use serde_json::Value;

use crate::{Money, PaymentError, Provider};

/// Reads fields of an answer. A missing or odd field is an error, not a default.
#[derive(Clone, Copy)]
pub(crate) struct Answer<'a> {
    pub provider: Provider,
    pub json: &'a Value,
}

impl<'a> Answer<'a> {
    pub fn new(provider: Provider, json: &'a Value) -> Self {
        Self { provider, json }
    }

    pub fn unexpected(&self, what: &'static str) -> PaymentError {
        PaymentError::UnexpectedResponse {
            provider: self.provider,
            what,
        }
    }

    pub fn find(&self, path: &str) -> Option<&'a str> {
        self.json.pointer(path)?.as_str()
    }

    pub fn text(&self, path: &str, what: &'static str) -> Result<&'a str, PaymentError> {
        self.find(path).ok_or_else(|| self.unexpected(what))
    }

    pub fn id(&self, path: &str) -> Result<&'a str, PaymentError> {
        let value = self.text(path, "an answer without an id")?;
        crate::http::id(value).map_err(|_| self.unexpected("a malformed id"))
    }

    pub fn list(&self, path: &str) -> &'a [Value] {
        self.json
            .pointer(path)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    pub fn at(&self, json: &'a Value) -> Self {
        Self {
            provider: self.provider,
            json,
        }
    }

    pub fn integer_money(&self, value: &str, currency: &str) -> Result<Money, PaymentError> {
        let number = self
            .json
            .pointer(value)
            .and_then(Value::as_i64)
            .ok_or_else(|| self.unexpected("an answer without an amount"))?;
        let code = self.text(currency, "an answer without a currency")?;
        Money::from_wire_integer(self.provider, number, code)
    }

    pub fn decimal_money(&self, value: &str, currency: &str) -> Result<Money, PaymentError> {
        let number = self.text(value, "an answer without an amount")?;
        let code = self.text(currency, "an answer without a currency")?;
        Money::from_wire_decimal(self.provider, number, code)
    }
}
