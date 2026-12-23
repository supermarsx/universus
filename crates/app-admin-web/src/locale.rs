//! The texts of the admin site.
//!
//! Texts are in `locales/<language>/<area>.json`, from key to text; a key
//! starts with the name of its area. The shared components take theirs from
//! `shell.json` of the player site, and a text here replaces the one there.
//! Page templates write `{{key}}`, scripts `t('key', { name })`.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde_json::Value;

pub(crate) const LANGUAGE: &str = "en-US";

const AREAS: &[&str] = &[
    include_str!("../../app-web-frontend/locales/en-US/shell.json"),
    include_str!("../locales/en-US/admin.json"),
    include_str!("../locales/en-US/overview.json"),
    include_str!("../locales/en-US/security.json"),
    include_str!("../locales/en-US/people.json"),
    include_str!("../locales/en-US/configuration.json"),
];

static TEXTS: LazyLock<BTreeMap<String, Value>> = LazyLock::new(|| {
    AREAS
        .iter()
        .flat_map(|area| {
            serde_json::from_str::<BTreeMap<String, Value>>(area).expect("a file in locales/")
        })
        .collect()
});

/// The text of a key. A missing one is a mistake that the tests find.
pub(crate) fn text(key: &str) -> &'static str {
    match TEXTS.get(key) {
        Some(Value::String(text)) => text,
        _ => {
            tracing::error!(key, "text does not exist");
            ""
        }
    }
}

/// Replaces each `{{key}}` of a template by its escaped text. Never apply it
/// to anything that contains input.
pub(crate) fn render(template: &str) -> String {
    let mut parts = template.split("{{");
    let mut result = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (key, rest) = part.split_once("}}").expect("}} after {{");
        result.push_str(&escape(text(key)));
        result.push_str(rest);
    }
    result
}

/// The script that gives the browser its texts.
pub(crate) fn script() -> String {
    let texts = serde_json::to_string(&*TEXTS).expect("texts are plain strings");
    format!("globalThis.universusText={texts};\n")
}

/// Escapes text for HTML contents and quoted attributes.
pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_are_filled_and_escaped() {
        assert_eq!(render("<h1>{{shell.cancel}}</h1>"), "<h1>Cancel</h1>");
        assert_eq!(
            escape("<a href='x'>&\""),
            "&lt;a href=&#39;x&#39;&gt;&amp;&quot;"
        );
    }

    /// Every `t('...')` and `{{...}}` of this crate has a text.
    #[test]
    fn every_used_text_exists() {
        fn visit(directory: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    visit(&path, found);
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                let code = source.split("#[cfg(test)]").next().unwrap();
                for (open, close) in [
                    ("t('", '\''),
                    ("say('", '\''),
                    ("{{", '}'),
                    ("text(\"", '"'),
                ] {
                    for (at, _) in code.match_indices(open) {
                        let key = code[at + open.len()..].split(close).next().unwrap();
                        let whole = key.contains('.')
                            && key
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"._".contains(&b));
                        if whole {
                            found.push(key.to_string());
                        }
                    }
                }
            }
        }
        let mut found = Vec::new();
        visit(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        assert!(found.len() > 50, "{}", found.len());
        let missing: Vec<_> = found
            .iter()
            .filter(|key| !TEXTS.contains_key(*key))
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
