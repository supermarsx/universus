//! Keeps secrets and addresses of people out of the logs (PRV-019).
//!
//! Code must not log them in the first place. This is the net below it, for the
//! text of an error that quotes a URL, for example. It works on every text that
//! is written, so it looks at each one quickly and changes few.

use std::borrow::Cow;

/// Settings with these endings hold something that must not be seen.
const SECRET_SETTINGS: [&str; 12] = [
    "_KEY",
    "_KEYS",
    "_KEY_BASE64",
    "_KEYRING_JSON",
    "_PASSWORD",
    "_PEPPER",
    "_SECRET",
    "_SECRETS",
    "_TOKEN",
    "_WEBHOOK_IDS",
    "_SID",
    "_SECRET_KEY",
];
/// Shorter values are words that occur everywhere.
const MIN_SECRET: usize = 12;
/// The address of the admin site has 32 characters, codes in links more.
const MIN_HIDDEN_SEGMENT: usize = 32;

/// Secrets of this process, from its settings.
pub(crate) fn secrets_of(settings: impl Iterator<Item = (String, String)>) -> Vec<String> {
    let mut secrets = Vec::new();
    for (name, value) in settings {
        if SECRET_SETTINGS.iter().any(|ending| name.ends_with(ending)) {
            // Lists hold `id:secret` entries.
            secrets.extend(value.split([',', ':', '"']).map(str::to_string));
            secrets.push(value);
        } else if let Some((credentials, _)) = value
            .split_once("://")
            .and_then(|(_, rest)| rest.rsplit_once('@'))
        {
            secrets.extend(
                credentials
                    .split_once(':')
                    .map(|(_, password)| password.to_string()),
            );
        }
    }
    secrets.retain(|secret| secret.trim().len() >= MIN_SECRET);
    // The longest first: one may be part of another.
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets.dedup();
    secrets
}

pub(crate) fn redact<'a>(text: &'a str, secrets: &[String]) -> Cow<'a, str> {
    let mut text = Cow::Borrowed(text);
    if text.len() >= MIN_SECRET {
        for secret in secrets {
            if text.contains(secret.as_str()) {
                text = Cow::Owned(text.replace(secret.as_str(), "[secret]"));
            }
        }
    }
    let is_suspicious = text.contains("eyJ")
        || text.contains(['@', '?', '+'])
        || text.contains("earer ")
        || (text.len() > MIN_HIDDEN_SEGMENT && text.contains('/'));
    if !is_suspicious {
        return text;
    }
    let mut clean = String::with_capacity(text.len());
    let mut after_bearer = false;
    for part in text.split_inclusive(|sign: char| {
        sign.is_whitespace() || matches!(sign, '"' | '\'' | '(' | ')' | '<' | '>' | ',' | ';')
    }) {
        let end = part
            .char_indices()
            .next_back()
            .filter(|(_, sign)| !is_word_sign(*sign))
            .map_or(part.len(), |(at, _)| at);
        let (word, separator) = part.split_at(end);
        if after_bearer && !word.is_empty() {
            clean.push_str("[token]");
        } else {
            word_without_secrets(word, &mut clean);
        }
        if !word.is_empty() {
            after_bearer = word.eq_ignore_ascii_case("bearer");
        }
        clean.push_str(separator);
    }
    Cow::Owned(clean)
}

fn is_word_sign(sign: char) -> bool {
    !(sign.is_whitespace() || matches!(sign, '"' | '\'' | '(' | ')' | '<' | '>' | ',' | ';'))
}

fn word_without_secrets(word: &str, clean: &mut String) {
    // `eyJ` starts every signed token.
    if let Some(at) = word.find("eyJ") {
        if word[at..].matches('.').count() >= 2 {
            word_without_secrets(&word[..at], clean);
            clean.push_str("[token]");
            return;
        }
    }
    // A telephone number, as they are stored.
    if let Some(at) = word.find('+') {
        let digits = word[at + 1..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        if digits >= 8 {
            clean.push_str(&word[..at]);
            clean.push_str("[number]");
            clean.push_str(&word[at + 1 + digits..]);
            return;
        }
    }
    let (scheme, rest) = match word.find("://") {
        Some(at) => word.split_at(at + 3),
        None => ("", word),
    };
    let (place, query) = match rest.find('?') {
        // A question mark at the end of a sentence stays.
        Some(at) if at + 1 < rest.len() && rest[at..].contains('=') => (&rest[..at], true),
        _ => (rest, false),
    };
    clean.push_str(scheme);
    let place = match place.rfind('@') {
        Some(at) if !scheme.is_empty() => {
            clean.push_str("[credentials]");
            &place[at..]
        }
        Some(at) if at > 0 && place[at + 1..].contains('.') => {
            // `email=anna@example.com` keeps its name.
            let start = place[..at].rfind(['=', ':']).map_or(0, |start| start + 1);
            clean.push_str(&place[..start]);
            clean.push_str("[address]");
            ""
        }
        _ => place,
    };
    for (index, segment) in place.split('/').enumerate() {
        if index > 0 {
            clean.push('/');
        }
        let is_code = index > 0
            && segment.len() >= MIN_HIDDEN_SEGMENT
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            && segment.bytes().any(|byte| byte.is_ascii_digit());
        clean.push_str(if is_code { "[hidden]" } else { segment });
    }
    if query {
        clean.push_str("?[query]");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_addresses_are_hidden_and_the_rest_stays() {
        let secrets = secrets_of(
            [
                ("AUTH_SECOND_FACTOR_KEYS", "local:AAAABBBBCCCCDDDDEEEE"),
                (
                    "DATABASE_URL",
                    "postgres://service:hunter2hunter2@database:5432/x",
                ),
                ("SMTP_PASSWORD", "short"),
                ("PUBLIC_SITE_URL", "https://game.example"),
            ]
            .into_iter()
            .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        let clean = |text: &str| redact(text, &secrets).into_owned();
        for (text, expected) in [
            ("fleet 12 arrived", "fleet 12 arrived"),
            ("key AAAABBBBCCCCDDDDEEEE!", "key [secret]!"),
            (
                "password hunter2hunter2 refused",
                "password [secret] refused",
            ),
            (
                "error sending request for url (http://api:3000/api/auth/x?token=abc&b=1): closed",
                "error sending request for url (http://api:3000/api/auth/x?[query]): closed",
            ),
            (
                "amqp://user:pass@rabbitmq:5672 is gone",
                "amqp://[credentials]@rabbitmq:5672 is gone",
            ),
            (
                "no mail for Anna.B+x@example.com, sorry",
                "no mail for [address], sorry",
            ),
            ("email=anna@example.com", "email=[address]"),
            (
                "token eyJhbGciOi.eyJzdWIiOi.c2lnbmF0dXJl expired",
                "token [token] expired",
            ),
            (
                "Authorization: Bearer abc.def",
                "Authorization: Bearer [token]",
            ),
            (
                "GET /k3v9x2m1q8w7e6r5t4y3u2i1o0p9a8s7/api/admin/users",
                "GET /[hidden]/api/admin/users",
            ),
            (
                "/api/planets/:id/a_very_long_name_of_a_route_without_digits",
                "/api/planets/:id/a_very_long_name_of_a_route_without_digits",
            ),
            ("code for +12065550123.", "code for [number]."),
            ("1+1 at 12:00+00:00", "1+1 at 12:00+00:00"),
            ("is it ready?", "is it ready?"),
            ("Wer möchte, 「はい」/ a@", "Wer möchte, 「はい」/ a@"),
        ] {
            assert_eq!(clean(text), expected);
        }
    }

    #[test]
    fn an_ordinary_text_is_not_copied() {
        assert!(matches!(
            redact("scheduled task completed", &["0123456789abcdef".into()]),
            Cow::Borrowed(_)
        ));
    }
}
