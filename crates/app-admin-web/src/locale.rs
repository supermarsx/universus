//! The texts of the admin site.
//!
//! Texts are in `locales/<language>/<area>.json`, from key to text; a key
//! starts with the name of its area. The shared components take theirs from
//! `shell.json` of the player site, and a text here replaces the one there.
//! Page templates write `{{key}}`, scripts `t('key', { name })`.
//!
//! A text that is missing in a language is taken from en-US, and the log names
//! it when the site starts.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::HeaderMap;
use platform_auth::{browser_language, cookie_value, LANGUAGE_COOKIE};
use serde_json::Value;

const AREAS: usize = 8;

struct Source {
    tag: &'static str,
    /// The language's own name.
    name: &'static str,
    /// The texts shared with the player site come first.
    areas: [&'static str; AREAS],
    /// Player texts for the sky controls and names of game objects.
    named: [&'static str; 5],
}

/// Which of their texts name a code. The browser finds them as `name.<code>`,
/// next to those of `admin.json`, wherever it shows a code of the API.
const NAMES: &[&str] = &[
    "social.notice_type.",
    "commerce.ledger_kind.",
    "gameplay.mission.",
    "gameplay.unit.",
    "gameplay.tech.",
    "gameplay.building.",
];

/// Texts that keep their kind, as `name.badge.<code>.name`: an achievement and a
/// badge can have the same code and different names.
const NAMES_BY_KIND: &[&str] = &[
    "social.achievement.",
    "social.badge.",
    "social.reward.",
    "social.score.",
    "commerce.effect.",
    "commerce.item.",
];

macro_rules! player_text {
    ($tag:literal, $file:literal) => {
        include_str!(concat!("../../app-web-frontend/locales/", $tag, "/", $file))
    };
}

macro_rules! source {
    ($tag:literal, $name:literal) => {
        Source {
            tag: $tag,
            name: $name,
            named: [
                player_text!($tag, "public.json"),
                player_text!($tag, "account.json"),
                player_text!($tag, "social.json"),
                player_text!($tag, "commerce.json"),
                player_text!($tag, "gameplay.json"),
            ],
            areas: [
                player_text!($tag, "shell.json"),
                include_str!(concat!("../locales/", $tag, "/admin.json")),
                include_str!(concat!("../locales/", $tag, "/overview.json")),
                include_str!(concat!("../locales/", $tag, "/security.json")),
                include_str!(concat!("../locales/", $tag, "/people.json")),
                include_str!(concat!("../locales/", $tag, "/configuration.json")),
                include_str!(concat!("../locales/", $tag, "/watch.json")),
                include_str!(concat!("../locales/", $tag, "/tooltips.json")),
            ],
        }
    };
}

/// The languages of the site. English comes first: it is the fallback.
static SOURCES: &[Source] = &[
    source!("en-US", "English"),
    source!("pt-PT", "Português"),
    source!("es-ES", "Español"),
    source!("fr-FR", "Français"),
    source!("de-DE", "Deutsch"),
    source!("it-IT", "Italiano"),
];

type Texts = BTreeMap<String, Value>;

#[derive(Debug)]
pub(crate) struct Locale {
    pub(crate) tag: &'static str,
    pub(crate) name: &'static str,
    texts: Texts,
}

impl Source {
    fn texts(&self) -> Texts {
        let read = |file: &&str| {
            serde_json::from_str::<Texts>(file)
                .unwrap_or_else(|error| panic!("locales/{}: {error}", self.tag))
        };
        let named = self.named.iter().flat_map(read).filter_map(|(key, text)| {
            if key.starts_with("page.")
                || key.starts_with("public.sky.")
                || key.starts_with("public.passkey.")
                || key.starts_with("account.passkey.")
                || key.starts_with("public.login.mail_")
                || key == "public.login.code_hint"
                || key == "public.login.back"
            {
                return Some((key, text));
            }
            let code = NAMES
                .iter()
                .find_map(|area| key.strip_prefix(area))
                .or_else(|| {
                    let by_kind = NAMES_BY_KIND.iter().any(|area| key.starts_with(area));
                    by_kind.then(|| key.split_once('.'))?.map(|(_, code)| code)
                })?;
            text.is_string().then(|| (format!("name.{code}"), text))
        });
        // The own texts come last: they replace what has the same key.
        named.chain(self.areas.iter().flat_map(read)).collect()
    }
}

/// Fills in the English text where a translation is missing, and names those keys.
fn complete(texts: &mut Texts, english: &Texts) -> Vec<String> {
    let missing: Vec<_> = english
        .keys()
        .filter(|key| !texts.contains_key(*key))
        .cloned()
        .collect();
    for key in &missing {
        texts.insert(key.clone(), english[key].clone());
    }
    missing
}

static LOCALES: LazyLock<Vec<Locale>> = LazyLock::new(|| {
    let english = SOURCES[0].texts();
    SOURCES
        .iter()
        .map(|source| {
            let mut texts = source.texts();
            let missing = complete(&mut texts, &english);
            if !missing.is_empty() {
                tracing::warn!(
                    language = source.tag,
                    count = missing.len(),
                    keys = missing.join(" "),
                    "texts of the admin site shown in en-US"
                );
            }
            Locale {
                tag: source.tag,
                name: source.name,
                texts,
            }
        })
        .collect()
});

pub(crate) fn all() -> &'static [Locale] {
    &LOCALES
}

pub(crate) fn find(tag: &str) -> Option<&'static Locale> {
    all().iter().find(|locale| locale.tag == tag)
}

/// The language of a request: the saved choice, which counts for both sites,
/// then the wish of the browser, then English.
pub(crate) fn of_request(headers: &HeaderMap) -> &'static Locale {
    let chosen = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|cookies| cookies.to_str().ok())
        .find_map(|cookies| cookie_value(cookies, LANGUAGE_COOKIE))
        .and_then(find);
    let wanted = || {
        let accept = headers.get(ACCEPT_LANGUAGE)?.to_str().ok()?;
        find(browser_language(
            accept,
            &SOURCES.iter().map(|source| source.tag).collect::<Vec<_>>(),
        )?)
    };
    chosen.or_else(wanted).unwrap_or(&all()[0])
}

impl Locale {
    /// The text of a key. A missing one is a mistake that the tests find.
    pub(crate) fn text(&self, key: &str) -> &str {
        match self.texts.get(key) {
            Some(Value::String(text)) => text,
            _ => {
                tracing::error!(key, "text does not exist");
                ""
            }
        }
    }

    /// The name of a code. One without a name, such as a role that staff made,
    /// is shown as it is.
    pub(crate) fn name_of<'a>(&'a self, code: &'a str) -> &'a str {
        self.texts
            .get(&format!("name.{code}"))
            .and_then(Value::as_str)
            .unwrap_or(code)
    }

    /// Replaces each `{{key}}` of a template by its escaped text. Never apply it
    /// to anything that contains input.
    pub(crate) fn render(&self, template: &str) -> String {
        let mut parts = template.split("{{");
        let mut result = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let (key, rest) = part.split_once("}}").expect("}} after {{");
            result.push_str(&escape(self.text(key)));
            result.push_str(rest);
        }
        result
    }

    /// The script that gives the browser its texts.
    pub(crate) fn script(&self) -> String {
        let texts = serde_json::to_string(&self.texts).expect("texts are plain strings");
        format!("globalThis.universusText={texts};\n")
    }

    /// Name of that script.
    pub(crate) fn script_name(&self) -> String {
        format!("text-{}.js", self.tag)
    }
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
        assert_eq!(
            all()[0].render("<h1>{{shell.cancel}}</h1>"),
            "<h1>Cancel</h1>"
        );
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
                        // Only literal translation calls. A suffix of split() or
                        // closest() and a concatenated key prefix aren't keys.
                        if open != "{{"
                            && code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_')
                        {
                            continue;
                        }
                        let Some((key, rest)) = code[at + open.len()..].split_once(close) else {
                            continue;
                        };
                        if open != "{{" && rest.trim_start().starts_with('+') {
                            continue;
                        }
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
            .filter(|key| !all()[0].texts.contains_key(*key))
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    fn forms(value: &Value) -> BTreeMap<&str, &str> {
        match value {
            Value::String(text) => BTreeMap::from([("", text.as_str())]),
            Value::Object(forms) => forms
                .iter()
                .map(|(category, text)| (category.as_str(), text.as_str().unwrap()))
                .collect(),
            other => panic!("neither a text nor plural forms: {other}"),
        }
    }

    fn placeholders<'a>(forms: &BTreeMap<&str, &'a str>) -> std::collections::BTreeSet<&'a str> {
        forms
            .values()
            .flat_map(|text| text.split('{').skip(1))
            .filter_map(|part| part.split_once('}'))
            .map(|(name, _)| name)
            .filter(|name| name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .collect()
    }

    #[test]
    fn every_language_has_every_text_with_its_placeholders_and_plural_forms() {
        let english = SOURCES[0].texts();
        let mut wrong = Vec::new();
        for source in SOURCES {
            // CLDR: these four also have a form for millions.
            let categories: &[&str] = match source.tag {
                "en-US" | "de-DE" => &["one", "other"],
                "pt-PT" | "es-ES" | "fr-FR" | "it-IT" => &["many", "one", "other"],
                other => panic!("add the plural forms of {other}"),
            };
            let texts = source.texts();
            for key in english.keys().filter(|key| !texts.contains_key(*key)) {
                wrong.push(format!("{}: {key} is missing", source.tag));
            }
            for (key, value) in &texts {
                let Some(original) = english.get(key) else {
                    wrong.push(format!("{}: {key} is not in en-US", source.tag));
                    continue;
                };
                let (forms, original) = (forms(value), forms(original));
                let found: Vec<_> = forms.keys().copied().collect();
                let expected = if original.contains_key("") {
                    &[""][..]
                } else {
                    categories
                };
                if found != expected {
                    wrong.push(format!("{}: {key} has the forms {found:?}", source.tag));
                }
                if placeholders(&forms) != placeholders(&original) {
                    wrong.push(format!("{}: placeholders of {key}", source.tag));
                }
                if forms.values().any(|text| text.trim().is_empty()) {
                    wrong.push(format!("{}: {key} is empty", source.tag));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A new rule or sign needs its name and what it means in the texts.
    #[test]
    fn every_anticheat_rule_and_sign_is_explained() {
        let rules = include_str!("../../game-antiabuse/src/rules.rs");
        let settings = rules.split("[param(\"").skip(1);
        let settings: Vec<String> = settings
            .chain(rules.split("    param(\"").skip(1))
            .map(|rest| rest.split('"').next().unwrap())
            .map(|name| format!("configuration.anticheat.param.{name}"))
            .collect();
        assert!(settings.len() >= 30, "{settings:?}");
        let rules = rules.split("RuleKey {").nth(1).unwrap();
        let mut keys: Vec<String> = rules
            .split('}')
            .next()
            .unwrap()
            .lines()
            .filter_map(|line| line.split('"').nth(1))
            .map(|key| format!("safety.rule.{key}"))
            .collect();
        assert!(keys.len() >= 12, "{keys:?}");
        keys.extend(settings);
        for kind in [
            "automation",
            "arranged_battles",
            "joint_attacks",
            "detours",
            "detours_chain",
            "detours_feeders",
            "hidden_automation",
        ] {
            keys.push(format!("safety.explain.{kind}"));
        }
        let signs = include_str!("../../game-antiabuse/src/careful.rs");
        let signs: Vec<&str> = signs
            .split("name: \"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap())
            .collect();
        assert!(signs.len() >= 7, "{signs:?}");
        for sign in signs {
            let words: String = sign
                .chars()
                .flat_map(|c| c.is_uppercase().then_some('_').into_iter().chain([c]))
                .collect();
            keys.push(format!("name.{}", words.to_lowercase()));
        }
        let english = SOURCES[0].texts();
        for key in keys {
            assert!(english.contains_key(&key), "{key}");
        }
    }

    /// What the API sends as a code, staff read in their language.
    #[test]
    fn codes_have_the_names_that_players_see() {
        let german = find("de-DE").unwrap();
        for (code, name) in [
            ("metal_mine", "Metallmine"),
            ("light_fighter", "Leichter Jäger"),
            ("espionage", "Spionage"),
            ("shop_refund", "Erstattung eines Artikels"),
            ("combat_report", "Kampfbericht"),
        ] {
            assert_eq!(german.text(&format!("name.{code}")), name);
        }
        // The default roles, by the step that protects them.
        let step = include_str!("../../../database/sql/steps/138_staff_roles.sql");
        let roles = step
            .split("UPDATE roles SET protected = TRUE")
            .nth(1)
            .unwrap();
        let roles = roles.split(';').next().unwrap();
        let roles: Vec<_> = roles.split('\'').skip(1).step_by(2).collect();
        assert!(roles.len() >= 10, "{roles:?}");
        for role in roles {
            assert_ne!(german.text(&format!("name.{role}")), "", "{role}");
        }
    }

    /// An achievement and a badge may have the same code and different names, and
    /// the form offers every effect that a booster can have.
    #[test]
    fn achievements_badges_and_boosters_have_the_names_that_players_see() {
        let english = find("en-US").unwrap();
        assert_eq!(
            english.text("name.achievement.alliance_diplomat.name"),
            "War Council"
        );
        assert_eq!(english.text("name.badge.voyager.name"), "Voyager");
        let step = include_str!("../../../database/sql/steps/161_achievements.sql");
        let badges = step.split("INSERT INTO badges").nth(1).unwrap();
        let badges = badges.split("ON CONFLICT").next().unwrap();
        let badges: Vec<_> = badges
            .split("\n    ('")
            .skip(1)
            .map(|rest| rest.split('\'').next().unwrap())
            .collect();
        assert!(badges.len() >= 14, "{badges:?}");
        for badge in badges {
            assert_ne!(english.text(&format!("name.badge.{badge}.name")), "");
        }

        let effects = include_str!("../../platform-db/src/gameplay/effects.rs");
        let effects = effects.split("const fn key").nth(1).unwrap();
        let effects = effects.split("fn parse").next().unwrap();
        // The Crawler factor is reserved for Collector membership. Only
        // ModifierEffect::ALL can be awarded as an achievement booster.
        let effects: Vec<_> = effects
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|key| *key != "crawler")
            .collect();
        let form = include_str!("client/configuration/achievements.js");
        let form = form.split("BOOST_EFFECTS = [").nth(1).unwrap();
        let form = form.split(']').next().unwrap();
        let offered: Vec<_> = form.split('\'').skip(1).step_by(2).collect();
        assert_eq!(offered, effects);
        for effect in effects {
            assert_ne!(english.text(&format!("name.effect.{effect}")), "");
        }
    }

    #[test]
    fn a_missing_text_is_shown_in_english_and_named() {
        let mut german = SOURCES[4].texts();
        german.remove("admin.site");
        let english = SOURCES[0].texts();
        assert_eq!(complete(&mut german, &english), ["admin.site"]);
        assert_eq!(german["admin.site"], english["admin.site"]);
    }

    #[test]
    fn the_saved_choice_counts_before_the_browser() {
        let tag = |cookie: &str, accept: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(COOKIE, cookie.parse().unwrap());
            headers.insert(ACCEPT_LANGUAGE, accept.parse().unwrap());
            of_request(&headers).tag
        };
        assert_eq!(tag("a=b; universus_lang=de-DE", "fr"), "de-DE");
        assert_eq!(tag("universus_lang=xx", "pt-BR, fr;q=0.5"), "pt-PT");
        assert_eq!(tag("a=b", "ja"), "en-US");
        assert_eq!(of_request(&HeaderMap::new()).tag, "en-US");
    }
}
