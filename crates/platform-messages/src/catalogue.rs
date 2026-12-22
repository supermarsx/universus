use std::collections::BTreeMap;
use std::sync::LazyLock;

macro_rules! source {
    ($tag:literal) => {
        (
            $tag,
            include_str!(concat!(
                "../../app-web-frontend/locales/",
                $tag,
                "/mail.json"
            )),
        )
    };
}

/// English comes first: it is the fallback.
const SOURCES: [(&str, &str); 6] = [
    source!("en-US"),
    source!("pt-PT"),
    source!("es-ES"),
    source!("fr-FR"),
    source!("de-DE"),
    source!("it-IT"),
];

pub const LANGUAGES: [&str; 6] = {
    let mut tags = [""; 6];
    let mut index = 0;
    while index < 6 {
        tags[index] = SOURCES[index].0;
        index += 1;
    }
    tags
};

/// The texts of one language.
pub struct Texts {
    pub tag: &'static str,
    texts: BTreeMap<String, String>,
}

static CATALOGUE: LazyLock<Vec<Texts>> = LazyLock::new(|| {
    let read = |(tag, json): (&'static str, &str)| Texts {
        tag,
        texts: serde_json::from_str(json)
            .unwrap_or_else(|error| panic!("locales/{tag}/mail.json: {error}")),
    };
    let english = read(SOURCES[0]).texts;
    SOURCES
        .into_iter()
        .map(|source| {
            let mut language = read(source);
            let missing = english.len().saturating_sub(language.texts.len());
            if missing > 0 {
                tracing::warn!(
                    language = language.tag,
                    missing,
                    "message texts are in en-US"
                );
            }
            for (key, text) in &english {
                language
                    .texts
                    .entry(key.clone())
                    .or_insert_with(|| text.clone());
            }
            language
        })
        .collect()
});

/// The texts for a language tag, en-US if it is unknown or not chosen.
pub fn language(tag: Option<&str>) -> &'static Texts {
    tag.and_then(|tag| {
        CATALOGUE
            .iter()
            .find(|texts| texts.tag.eq_ignore_ascii_case(tag))
    })
    .unwrap_or(&CATALOGUE[0])
}

impl Texts {
    pub fn has(&self, key: &str) -> bool {
        self.texts.contains_key(key)
    }

    /// An unknown key is a mistake that the tests catch. A player would see
    /// nothing rather than the key.
    pub fn text(&self, key: &str) -> &str {
        self.texts.get(key).map_or_else(
            || {
                tracing::error!(key, "text does not exist");
                ""
            },
            String::as_str,
        )
    }

    /// Fills in `{names}`. A value is never searched for further names.
    pub fn format(&self, key: &str, values: &[(&str, &str)]) -> String {
        let mut rest = self.text(key);
        let mut result = String::with_capacity(rest.len() + 32);
        while let Some((before, after)) = rest.split_once('{') {
            result.push_str(before);
            let Some((name, after)) = after.split_once('}') else {
                result.push('{');
                rest = after;
                continue;
            };
            match values.iter().find(|(known, _)| *known == name) {
                Some((_, value)) => result.push_str(value),
                None => tracing::error!(key, name, "text has an unknown placeholder"),
            }
            rest = after;
        }
        result.push_str(rest);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn placeholders(text: &str) -> BTreeSet<String> {
        text.split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}'))
            .map(|(name, _)| name.to_string())
            .collect()
    }

    #[test]
    fn translations_have_only_known_keys_and_the_same_placeholders() {
        let english: BTreeMap<String, String> = serde_json::from_str(SOURCES[0].1).unwrap();
        for (tag, json) in SOURCES {
            let texts: BTreeMap<String, String> = serde_json::from_str(json).unwrap();
            for (key, text) in texts {
                let original = english
                    .get(&key)
                    .unwrap_or_else(|| panic!("{tag}: {key} is not in en-US"));
                assert_eq!(placeholders(&text), placeholders(original), "{tag}: {key}");
                assert!(!text.trim().is_empty(), "{tag}: {key}");
            }
        }
    }

    #[test]
    fn an_unknown_language_is_english_and_values_are_not_expanded() {
        assert_eq!(language(None).tag, "en-US");
        assert_eq!(language(Some("xx-XX")).tag, "en-US");
        assert_eq!(language(Some("DE-de")).tag, "de-DE");
        assert_eq!(
            language(None).format("mail.greeting", &[("name", "{name}{x}")]),
            "Hello {name}{x},"
        );
    }
}
