//! Detection only. Never rewrite a message, render a link, or resolve a host.
//! Reports remain exempt so a victim can give moderators the evidence.
use std::{collections::HashSet, sync::LazyLock};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

// Snapshot from https://data.iana.org/TLD/tlds-alpha-by-domain.txt.
// Keep it local so sending a message never needs a network request.
static SUFFIXES: LazyLock<HashSet<String>> = LazyLock::new(|| {
    include_str!("tlds.txt")
        .lines()
        .skip(1)
        .chain(["example", "invalid", "test", "local", "onion"])
        .map(str::to_ascii_lowercase)
        .collect()
});

const REFUSAL: &str = "Links and requests for passwords or security codes are not allowed";

fn fold(c: char) -> Option<char> {
    Some(match c {
        '\u{ad}'
        | '\u{34f}'
        | '\u{200b}'..='\u{200f}'
        | '\u{2060}'..='\u{206f}'
        | '\u{feff}'
        | '\u{e0000}'..='\u{e007f}' => return None,
        c if is_combining_mark(c) => return None,
        '。' | '｡' | '·' | '•' | '∙' | '․' | '﹒' | '∘' | 'ꓸ' | '点' => '.',
        '∕' | '⁄' | '\\' => '/',
        '꞉' | '∶' => ':',
        'а' | 'α' => 'a',
        'с' | 'ϲ' => 'c',
        'е' | 'ε' => 'e',
        'і' | 'ι' => 'i',
        'һ' => 'h',
        'м' | 'μ' => 'm',
        'о' | 'ο' => 'o',
        'р' | 'ρ' => 'p',
        'ѕ' => 's',
        'т' | 'τ' => 't',
        'х' | 'χ' => 'x',
        'у' => 'y',
        c => c,
    })
}

fn decode(text: &str) -> String {
    let mut bytes = text.as_bytes().iter().copied().peekable();
    let mut result = Vec::with_capacity(text.len());
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let mut probe = bytes.clone();
            let digit = |b: u8| (b as char).to_digit(16);
            if let (Some(a), Some(b)) = (probe.next().and_then(digit), probe.next().and_then(digit))
            {
                result.push((a * 16 + b) as u8);
                bytes = probe;
                continue;
            }
        }
        result.push(c);
    }
    String::from_utf8_lossy(&result).into_owned()
}

fn looks_like_address(text: &str) -> bool {
    let compact: String = text
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ':' | '/'))
        .collect();
    if [
        "://",
        "http:",
        "https:",
        "hxxp:",
        "hxxps:",
        "ftp:",
        "mailto:",
        "javascript:",
        "data:text/",
        "discordgg/",
        "wwwdot",
    ]
    .iter()
    .any(|token| compact.contains(token))
    {
        return true;
    }
    let flat: String = text
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '[' | ']' | '(' | ')' | '{' | '}' | '<' | '>' | '*' | '_' | '~' | '|' | '`'
                )
        })
        .collect();
    if flat.contains("www.") || flat.contains("//") && flat.contains('.') {
        return true;
    }
    for word in flat.split(|c: char| !c.is_ascii_digit() && c != '.') {
        let mut run = 0;
        for part in word.split('.') {
            if part.parse::<u8>().is_ok() {
                run += 1;
            } else {
                run = 0;
            }
            if run >= 4 {
                return true;
            }
        }
    }
    for (index, _) in text.match_indices('.') {
        if !text[..index]
            .chars()
            .rev()
            .take(12)
            .any(char::is_alphanumeric)
        {
            continue;
        }
        let rest = &text[index + 1..];
        // Keep ordinary sentence boundaries, e.g. "Ready. It is time."
        let sentence =
            rest.starts_with(char::is_whitespace) && text[..index].ends_with(char::is_alphanumeric);
        let suspicious = |suffix: &str| {
            if sentence {
                // A separated suffix can also be the first word of the next sentence.
                matches!(
                    suffix,
                    "com" | "net" | "org" | "xyz" | "gg" | "io" | "ru" | "test"
                )
            } else {
                SUFFIXES.contains(suffix)
            }
        };
        let mut suffix = String::new();
        for c in rest.chars().take(80) {
            if c.is_alphabetic() {
                suffix.push(c);
            } else if c == '0' && !suffix.is_empty() {
                suffix.push('o');
            } else if c.is_whitespace() || "[](){}<>*_-|~".contains(c) {
                if suspicious(&suffix) {
                    return true;
                }
            } else {
                break;
            }
            if suffix.len() > 63 {
                break;
            }
        }
        if suspicious(&suffix) || rest.trim_start().starts_with("xn--") {
            return true;
        }
        if !sentence && rest.starts_with(char::is_alphabetic) {
            let label: String = rest
                .chars()
                .take_while(|c| c.is_alphabetic())
                .take(64)
                .collect();
            if label.chars().count() >= 2 {
                return true;
            }
        }
    }
    false
}

pub fn check_player_text(value: &str) -> Result<(), String> {
    let mut text = value.to_owned();
    for _ in 0..3 {
        if !text.contains('%') {
            break;
        }
        text = decode(&text);
    }
    let mut text: String = text
        .nfkd()
        .flat_map(char::to_lowercase)
        .filter_map(fold)
        .collect();
    for dot in [
        "&period;", "&#46;", "&#x2e;", "[dot]", "(dot)", "{dot}", " dot ", " d0t ", " ponto ",
        " punto ", " punkt ", "[.]", "(.)", " d o t ", "[d.o.t]", "[d0t]", " dot:", " (dot) ",
        " [.] ", "&#046;", "&#x002e;", "&dot;", "(ponto)", "(punto)",
    ] {
        if text.contains(dot) {
            text = text.replace(dot, " . ");
        }
    }
    // Compact bracketed separators such as [ d-o-t ] without converting
    // normal words like "dot" inside a sentence to punctuation.
    let joined: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_'))
        .collect();
    if ["[dot]", "(dot)", "{dot}", "[d0t]", "(d0t)"]
        .iter()
        .any(|key| joined.contains(key))
    {
        return Err(REFUSAL.into());
    }
    let letters: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
    if looks_like_address(&text)
        || [
            "sendmeyourpassword",
            "sendmepassword",
            "sendmeyourpasscode",
            "givemeyourpassword",
            "tellmeyourpassword",
            "sendmeyourbackupcode",
            "sendmeyouronetimecode",
            "sendmeyourotp",
            "enteryourpasswordhere",
            "verifyyouraccountat",
            "sendyourpassword",
            "sendmeyour2fa",
            "sendmeyourlogincode",
            "sendmeyourverificationcode",
            "shareyourpasswordwithme",
            "sendyourrecoverycode",
            "enviameatuapalavrapasse",
            "enviametucontrasena",
            "schickmirdeinpasswort",
            "envoietonmotdepasse",
            "inviamilatuapassword",
        ]
        .iter()
        .any(|phrase| letters.contains(phrase))
    {
        return Err(REFUSAL.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn player_surfaces_reject_links_but_reports_can_describe_them() {
        for text in [
            "https://example.test",
            "site [.] c o m",
            "site dot org",
            "site。net",
            "sіte.cоm",
            "h x x p s : / / example",
            "w w w . sample . com",
            "site%252ecom",
            "site&#46;org",
            "site\u{200b}.io",
            "ｓｉｔｅ．ｄｅ",
            "192.0.2.1:8000",
            "site[dot]xyz",
            "site [ d-o-t ] com",
            "site [.] c0m",
            "site d o t com",
            "site (dot) c_o_m",
            "send me your OTP",
            "example.co.uk/",
            "send me your password",
            "send me your 2FA code",
        ] {
            assert!(crate::check_body(text).is_err(), "{text}");
            assert!(crate::check_subject(text).is_err(), "{text}");
        }
        assert!(crate::check_optional_note(Some("https://example.test"), "note", 500).is_ok());
    }
    #[test]
    fn game_chat_and_normal_prose_remain_usable() {
        for text in [
            "@Alice [1:207:6] 2.5M at 14:30",
            "Ready. It is time.",
            "Olá. Vou enviar 1.500.000 de metal.",
            "Build a rally point at 3:00",
            "hello... anyone?",
            "1.5% extra",
            "Never share your password.",
            "👩‍🚀",
        ] {
            assert_eq!(check_player_text(text), Ok(()), "{text}");
        }
    }
}
