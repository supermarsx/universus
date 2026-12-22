//! Signatures of the messages that providers send to us.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::Sha256;

/// How far the clock of a sender may be off.
const TOLERANCE_SECONDS: i64 = 300;

/// A report about an email carries `t=<unix time>,v1=<hex>`, where the second
/// part is the HMAC-SHA256 of `<unix time>.<body>`.
pub fn report_signature_is_valid(secret: &str, header: &str, body: &[u8], now: i64) -> bool {
    let part = |name: &str| {
        header
            .split(',')
            .filter_map(|part| part.trim().split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    };
    let (Some(time), Some(signature)) = (part("t"), part("v1")) else {
        return false;
    };
    let fresh = time
        .parse::<i64>()
        .is_ok_and(|time| now.abs_diff(time) <= TOLERANCE_SECONDS as u64);
    let Some(signature) = from_hex(signature).filter(|_| fresh) else {
        return false;
    };
    let mut mac = <Hmac<Sha256>>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(time.as_bytes());
    mac.update(b".");
    mac.update(body);
    mac.verify_slice(&signature).is_ok()
}

/// Twilio signs the public address of the route followed by the names and
/// values of the form in the order of the names, with HMAC-SHA1.
pub fn form_signature_is_valid(
    secret: &str,
    header: &str,
    public_url: &str,
    form: &[(String, String)],
) -> bool {
    let Ok(signature) = STANDARD.decode(header.trim()) else {
        return false;
    };
    let mut fields: Vec<_> = form.iter().collect();
    fields.sort();
    let mut mac = <Hmac<Sha1>>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(public_url.as_bytes());
    for (name, value) in fields {
        mac.update(name.as_bytes());
        mac.update(value.as_bytes());
    }
    mac.verify_slice(&signature).is_ok()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_are_signed_as_in_the_example_of_twilio() {
        let field = |name: &str, value: &str| (name.to_string(), value.to_string());
        let form = [
            field("To", "+18005551212"),
            field("CallSid", "CA1234567890ABCDE"),
            field("Digits", "1234"),
            field("From", "+12349013030"),
            field("Caller", "+12349013030"),
        ];
        let url = "https://mycompany.com/myapp.php?foo=1&bar=2";
        let valid = |secret, url, form: &[_]| {
            form_signature_is_valid(secret, "0/KCTR6DLpKmkAf8muzZqo1nDgQ=", url, form)
        };
        assert!(valid("12345", url, &form));
        assert!(!valid("12346", url, &form));
        assert!(!valid("12345", "https://mycompany.com/", &form));
        assert!(!valid("12345", url, &form[1..]));
        assert!(!form_signature_is_valid("12345", "", url, &form));
    }

    #[test]
    fn reports_need_a_fresh_signature_of_the_body() {
        let sign = |time: i64| {
            let mut mac = <Hmac<Sha256>>::new_from_slice(b"secret").unwrap();
            mac.update(format!("{time}.body").as_bytes());
            let hex: String = mac
                .finalize()
                .into_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!("t={time},v1={hex}")
        };
        let valid =
            |header: &str, body: &[u8]| report_signature_is_valid("secret", header, body, 10_000);
        assert!(valid(&sign(10_000), b"body"));
        assert!(!valid(&sign(10_000), b"other"));
        assert!(!valid(&sign(9_000), b"body"));
        assert!(!valid(&sign(10_000).replace("t=10000", "t=10001"), b"body"));
        assert!(!valid("t=10000,v1=", b"body") && !valid("", b"body"));
    }
}
