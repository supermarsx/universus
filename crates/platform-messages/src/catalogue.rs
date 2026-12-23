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
            include_str!(concat!(
                "../../app-web-frontend/locales/",
                $tag,
                "/social.json"
            )),
        )
    };
}

/// The language, its message texts and the texts of the site that have the
/// achievements. English comes first: it is the fallback.
const SOURCES: [(&str, &str, &str); 6] = [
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

/// A text, or its forms by CLDR category ("one", "many", "other").
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(untagged)]
enum Entry {
    Text(String),
    Forms(BTreeMap<String, String>),
}

/// The texts of one language.
pub struct Texts {
    pub tag: &'static str,
    texts: BTreeMap<String, Entry>,
    /// Achievements and badges, by the keys of the site.
    awards: BTreeMap<String, Entry>,
}

static CATALOGUE: LazyLock<Vec<Texts>> = LazyLock::new(|| {
    let read = |(tag, json, site): (&'static str, &str, &str)| {
        let mut awards: BTreeMap<String, Entry> = serde_json::from_str(site)
            .unwrap_or_else(|error| panic!("locales/{tag}/social.json: {error}"));
        awards.retain(|key, _| {
            key.starts_with("social.achievement.") || key.starts_with("social.badge.")
        });
        Texts {
            tag,
            texts: serde_json::from_str(json)
                .unwrap_or_else(|error| panic!("locales/{tag}/mail.json: {error}")),
            awards,
        }
    };
    let english = read(SOURCES[0]).texts;
    SOURCES
        .into_iter()
        .map(|source| {
            let mut language = read(source);
            let missing: Vec<&str> = english
                .keys()
                .filter(|key| !language.texts.contains_key(*key))
                .map(String::as_str)
                .collect();
            if !missing.is_empty() {
                tracing::warn!(
                    language = language.tag,
                    count = missing.len(),
                    keys = missing.join(" "),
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

    /// The `name` or `description` of an achievement, `None` for one that the
    /// site does not know.
    pub fn achievement(&self, code: &str, part: &str) -> Option<&str> {
        self.award(&format!("social.achievement.{code}.{part}"))
    }

    /// Like [`Texts::achievement`], for a badge.
    pub fn badge(&self, code: &str, part: &str) -> Option<&str> {
        self.award(&format!("social.badge.{code}.{part}"))
    }

    fn award(&self, key: &str) -> Option<&str> {
        match self.awards.get(key)? {
            Entry::Text(text) => Some(text),
            Entry::Forms(_) => None,
        }
    }

    /// An unknown key is a mistake that the tests catch. A player would see
    /// nothing rather than the key.
    pub fn text(&self, key: &str) -> &str {
        self.form(key, "other")
    }

    fn form(&self, key: &str, category: &str) -> &str {
        let text = match self.texts.get(key) {
            Some(Entry::Text(text)) => Some(text),
            Some(Entry::Forms(forms)) => forms.get(category).or_else(|| forms.get("other")),
            None => None,
        };
        text.map_or_else(
            || {
                tracing::error!(key, "text does not exist");
                ""
            },
            String::as_str,
        )
    }

    /// Fills in `{names}`. A value is never searched for further names.
    pub fn format(&self, key: &str, values: &[(&str, &str)]) -> String {
        self.fill(key, self.text(key), values)
    }

    /// Like `format`, with the form of the text that the count asks for.
    /// `{count}` is filled in the way the language writes numbers.
    pub fn format_count(&self, key: &str, count: i64, values: &[(&str, &str)]) -> String {
        let number = self.number(&count.to_string());
        let mut all = vec![("count", number.as_str())];
        all.extend_from_slice(values);
        self.fill(key, self.form(key, plural_category(self.tag, count)), &all)
    }

    /// Writes "1234.50" with the marks of the language. Anything that is not a
    /// plain number stays as it is.
    pub fn number(&self, plain: &str) -> String {
        let (sign, digits) = match plain.strip_prefix('-') {
            Some(digits) => ("-", digits),
            None => ("", plain),
        };
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
        if whole.is_empty() || !is_number(whole) || !is_number(fraction) {
            return plain.to_string();
        }
        let mut result = sign.to_string();
        // Portuguese, Spanish and Italian group from five digits on, as the site does.
        let least = if matches!(self.tag, "pt-PT" | "es-ES" | "it-IT") {
            5
        } else {
            4
        };
        for (index, digit) in whole.chars().enumerate() {
            let left = whole.len() - index;
            if index > 0 && left % 3 == 0 && whole.len() >= least {
                result.push_str(self.text("mail.format.thousands"));
            }
            result.push(digit);
        }
        if !fraction.is_empty() {
            result.push_str(self.text("mail.format.decimal"));
            result.push_str(fraction);
        }
        result
    }

    fn fill(&self, key: &str, text: &str, values: &[(&str, &str)]) -> String {
        let mut rest = text;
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

/// The CLDR category of a whole number. "many" is for whole millions, which
/// need a "de" or "di": "1 000 000 de pontos".
fn plural_category(tag: &str, count: i64) -> &'static str {
    let has_many = !matches!(tag, "en-US" | "de-DE");
    match count.unsigned_abs() {
        1 => "one",
        0 if tag == "fr-FR" => "one",
        count if has_many && count != 0 && count % 1_000_000 == 0 => "many",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    impl Entry {
        fn forms(&self) -> BTreeMap<&str, &str> {
            match self {
                Self::Text(text) => BTreeMap::from([("", text.as_str())]),
                Self::Forms(forms) => forms
                    .iter()
                    .map(|(name, text)| (name.as_str(), text.as_str()))
                    .collect(),
            }
        }
    }

    fn placeholders(text: &str) -> BTreeSet<String> {
        text.split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}'))
            .map(|(name, _)| name.to_string())
            .collect()
    }

    #[test]
    fn translations_have_only_known_keys_and_the_same_placeholders() {
        let english: BTreeMap<String, Entry> = serde_json::from_str(SOURCES[0].1).unwrap();
        for (tag, json, _) in SOURCES {
            let texts: BTreeMap<String, Entry> = serde_json::from_str(json).unwrap();
            for (key, entry) in texts {
                let original = english
                    .get(&key)
                    .unwrap_or_else(|| panic!("{tag}: {key} is not in en-US"))
                    .forms();
                let forms = entry.forms();
                let expected: Vec<&str> = match (original.contains_key(""), tag) {
                    (true, _) => vec![""],
                    (false, "en-US" | "de-DE") => vec!["one", "other"],
                    (false, _) => vec!["many", "one", "other"],
                };
                assert_eq!(
                    forms.keys().copied().collect::<Vec<_>>(),
                    expected,
                    "{tag}: {key}"
                );
                for text in forms.values() {
                    // A language may leave out a part of a date.
                    if !key.starts_with("mail.format.") {
                        let source = original.values().next_back().unwrap();
                        assert_eq!(placeholders(text), placeholders(source), "{tag}: {key}");
                    }
                    // The mark between thousands can be a space.
                    assert!(!text.is_empty(), "{tag}: {key}");
                }
            }
        }
    }

    #[test]
    fn no_message_text_is_missing_in_any_language() {
        let english: BTreeMap<String, Entry> = serde_json::from_str(SOURCES[0].1).unwrap();
        for (tag, json, _) in SOURCES {
            let texts: BTreeMap<String, Entry> = serde_json::from_str(json).unwrap();
            let missing: Vec<&String> = english
                .keys()
                .filter(|key| !texts.contains_key(*key))
                .collect();
            assert!(missing.is_empty(), "{tag}: {missing:?}");
        }
    }

    #[test]
    fn counts_and_numbers_follow_the_language() {
        assert_eq!(plural_category("de-DE", 1), "one");
        assert_eq!(plural_category("de-DE", 1_000_000), "other");
        assert_eq!(plural_category("fr-FR", 0), "one");
        assert_eq!(plural_category("pt-PT", 0), "other");
        assert_eq!(plural_category("pt-PT", 2_000_000), "many");
        for (tag, small, large) in [
            ("en-US", "1,234.50", "12,345"),
            ("pt-PT", "1234,50", "12\u{a0}345"),
            ("es-ES", "1234,50", "12.345"),
            ("fr-FR", "1\u{a0}234,50", "12\u{a0}345"),
            ("de-DE", "1.234,50", "12.345"),
            ("it-IT", "1234,50", "12.345"),
        ] {
            let texts = language(Some(tag));
            assert_eq!(texts.number("1234.50"), small, "{tag}");
            assert_eq!(texts.number("12345"), large, "{tag}");
            assert_eq!(texts.number("n/a"), "n/a");
        }
        assert_eq!(
            language(None).format_count("mail.summary.subject", 1, &[]),
            "1 new notification"
        );
        assert_eq!(
            language(None).format_count("mail.summary.subject", 1200, &[]),
            "1,200 new notifications"
        );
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
