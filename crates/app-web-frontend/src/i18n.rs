//! Translations.
//!
//! Texts are in `locales/<language>/<area>.json`: one flat object per page
//! area, from key to text. A key starts with the name of its area; page titles
//! start with `page.` and are in the file of the area that owns the page.
//!
//! - A text may contain `{placeholders}`.
//! - A text that depends on a number is an object with the CLDR plural
//!   categories of the language (`one`, `many`, `other`) and is used from the
//!   browser script with `t(key, { count })`.
//! - A text missing in a language is taken from en-US and reported once, when
//!   the site starts.
//!
//! Page bodies are templates: `{{key}}` becomes the escaped text. Rust code
//! that needs a value uses [`Locale::text`] or [`Locale::format`].
//!
//! To add a language, add its files and one line in [`SOURCES`].

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock};

use axum::extract::{Extension, FromRequestParts};
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use serde::Serialize;

use crate::layout::escape;
use crate::AppState;

pub(crate) const COOKIE_NAME: &str = platform_auth::LANGUAGE_COOKIE;
/// Marks and lengthens every text, to find untranslated and clipped ones.
/// Not in a release build, and only where developer pages are on.
#[cfg(debug_assertions)]
pub(crate) const PSEUDO_TAG: &str = "en-XA";

const AREAS: usize = 14;

struct Source {
    tag: &'static str,
    /// The language's own name.
    name: &'static str,
    areas: [(&'static str, &'static str); AREAS],
}

macro_rules! source {
    ($tag:literal, $name:literal) => {
        source!(@areas $tag, $name, "shell", "public", "errors", "gameplay", "social", "commerce", "account", "assistant", "ads", "refusals", "help", "tooltips", "forecast", "prizes")
    };
    (@areas $tag:literal, $name:literal, $($area:literal),+) => {
        Source {
            tag: $tag,
            name: $name,
            areas: [$(($area, include_str!(concat!("../locales/", $tag, "/", $area, ".json")))),+],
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(untagged)]
pub(crate) enum Message {
    Text(String),
    Plural(BTreeMap<String, String>),
}

type Texts = BTreeMap<String, Message>;

#[derive(Debug)]
pub(crate) struct Locale {
    pub(crate) tag: &'static str,
    pub(crate) name: &'static str,
    texts: Texts,
}

impl Source {
    fn texts(&self) -> Texts {
        self.areas
            .iter()
            .flat_map(|(area, json)| {
                serde_json::from_str::<Texts>(json)
                    .unwrap_or_else(|error| panic!("locales/{}/{area}.json: {error}", self.tag))
            })
            .collect()
    }
}

static LOCALES: LazyLock<Vec<Locale>> = LazyLock::new(|| {
    let english = SOURCES[0].texts();
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut locales: Vec<_> = SOURCES
        .iter()
        .map(|source| {
            let mut texts = source.texts();
            let missing = complete(&mut texts, &english);
            if !missing.is_empty() {
                tracing::warn!(
                    language = source.tag,
                    count = missing.len(),
                    keys = missing.join(" "),
                    "texts shown in en-US"
                );
            }
            Locale {
                tag: source.tag,
                name: source.name,
                texts,
            }
        })
        .collect();
    #[cfg(debug_assertions)]
    locales.push(Locale {
        tag: PSEUDO_TAG,
        name: "Pseudo",
        texts: english
            .iter()
            .map(|(key, message)| {
                let message = match message {
                    Message::Text(text) => Message::Text(pseudo(text)),
                    Message::Plural(forms) => Message::Plural(
                        forms
                            .iter()
                            .map(|(category, text)| (category.clone(), pseudo(text)))
                            .collect(),
                    ),
                };
                (key.clone(), message)
            })
            .collect(),
    });
    locales
});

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

/// Every language, the pseudo language last.
pub(crate) fn all() -> &'static [Locale] {
    &LOCALES
}

/// The languages offered to players.
pub(crate) fn offered(developer: bool) -> &'static [Locale] {
    let count = if developer {
        LOCALES.len()
    } else {
        SOURCES.len()
    };
    &LOCALES[..count]
}

pub(crate) fn default_locale() -> &'static Locale {
    &LOCALES[0]
}

pub(crate) fn find(tag: &str, developer: bool) -> Option<&'static Locale> {
    offered(developer)
        .iter()
        .find(|locale| locale.tag.eq_ignore_ascii_case(tag))
}

#[cfg(debug_assertions)]
fn pseudo(text: &str) -> String {
    let mut result = String::from("⟦");
    let mut placeholder = false;
    for character in text.chars() {
        placeholder = (placeholder || character == '{') && character != '}';
        result.push(match character {
            _ if placeholder => character,
            'a' => 'á',
            'e' => 'ë',
            'i' => 'î',
            'o' => 'ö',
            'u' => 'û',
            'A' => 'Å',
            'E' => 'É',
            'O' => 'Ø',
            other => other,
        });
    }
    // German and Portuguese run about a third longer than English.
    result.extend(std::iter::repeat_n('~', text.chars().count().div_ceil(3)));
    result.push('⟧');
    result
}

impl Locale {
    /// The text of a key. An unknown key is a mistake that the tests catch; a
    /// player would see nothing rather than the key.
    pub(crate) fn text(&self, key: &str) -> &str {
        match self.texts.get(key) {
            Some(Message::Text(text)) => text,
            _ => {
                tracing::error!(key, "text does not exist");
                ""
            }
        }
    }

    /// The text of a key that may not exist.
    pub(crate) fn known_text(&self, key: &str) -> Option<&str> {
        match self.texts.get(key) {
            Some(Message::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// A text with its `{placeholders}` filled in. The result is not escaped.
    pub(crate) fn format(&self, key: &str, values: &[(&str, &str)]) -> String {
        fill(self.text(key), "{", "}", |name| {
            values
                .iter()
                .find(|(candidate, _)| *candidate == name)
                .map(|(_, value)| value.to_string())
        })
    }

    /// Replaces each `{{key}}` of a page template by its escaped text.
    /// Never apply it to anything that contains player input.
    pub(crate) fn render(&self, template: &str) -> String {
        fill(template, "{{", "}}", |key| Some(escape(self.text(key))))
    }

    /// Title of the page at a path.
    pub(crate) fn page_title(&self, path: &str) -> &str {
        self.text(&page_key(path))
    }

    /// The script that gives the browser its texts.
    pub(crate) fn script(&self) -> String {
        let texts = serde_json::to_string(&self.texts).expect("texts are plain strings");
        format!("globalThis.universusText={texts};\n")
    }

    /// The same for pages without a session: what `script`, their own one,
    /// names, and what it puts together from a code of the server.
    pub(crate) fn script_for(&self, script: &str) -> String {
        const BY_CODE: [&str; 3] = ["shell.", "public.", "refusals."];
        // Read once: looking for each key in the whole script takes seconds.
        let named: std::collections::HashSet<_> = script.split('\'').collect();
        let texts: BTreeMap<_, _> = self
            .texts
            .iter()
            .filter(|(key, _)| {
                BY_CODE.iter().any(|area| key.starts_with(area)) || named.contains(key.as_str())
            })
            .collect();
        let texts = serde_json::to_string(&texts).expect("texts are plain strings");
        format!("globalThis.universusText={texts};\n")
    }
}

/// `/account/2fa` is `page.account.2fa`; `/` is `page.home`.
pub(crate) fn page_key(path: &str) -> String {
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".html").unwrap_or(path);
    match path {
        "" | "index" => "page.home".to_string(),
        path => format!("page.{}", path.replace('/', ".")),
    }
}

fn fill(template: &str, open: &str, close: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once(open) {
        result.push_str(before);
        let Some((name, after)) = after.split_once(close) else {
            result.push_str(open);
            rest = after;
            continue;
        };
        match value(name) {
            Some(value) => result.push_str(&value),
            None => {
                result.push_str(open);
                result.push_str(name);
                result.push_str(close);
            }
        }
        rest = after;
    }
    result.push_str(rest);
    result
}

/// The language of a request: the saved choice, then the browser's
/// preferences, then English.
pub(crate) fn negotiate(headers: &HeaderMap, developer: bool) -> &'static Locale {
    let text = |name| {
        headers
            .get(name)
            .and_then(|value: &axum::http::HeaderValue| value.to_str().ok())
    };
    if let Some(saved) = text(COOKIE)
        .and_then(|cookies| platform_auth::cookie_value(cookies, COOKIE_NAME))
        .and_then(|tag| find(tag, developer))
    {
        return saved;
    }
    let offered: Vec<_> = offered(false).iter().map(|locale| locale.tag).collect();
    text(ACCEPT_LANGUAGE)
        .and_then(|accept| platform_auth::browser_language(accept, &offered))
        .and_then(|tag| find(tag, false))
        .unwrap_or_else(default_locale)
}

/// Extracts the language of a request.
pub(crate) struct Language(pub(crate) &'static Locale);

#[axum::async_trait]
impl<S: Send + Sync> FromRequestParts<S> for Language {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let developer = Extension::<Arc<AppState>>::from_request_parts(parts, state)
            .await
            .is_ok_and(|Extension(state)| state.developer_pages);
        Ok(Self(negotiate(&parts.headers, developer)))
    }
}

/// The scripts with the texts of each language, by file name: for the game with
/// all of its pages, and for pages without a session.
pub(crate) fn scripts() -> HashMap<String, String> {
    all()
        .iter()
        .flat_map(|locale| {
            let game = [locale.script(), crate::page_changes::script(locale)].concat();
            let public = locale.script_for(&crate::client::PUBLIC_JS);
            [
                (format!("text-{}.js", locale.tag), game),
                (format!("text-{}.public.js", locale.tag), public),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Every place that names a text: page templates, Rust calls and scripts.
    fn used_keys() -> BTreeSet<String> {
        fn visit(directory: &std::path::Path, texts: &mut Vec<String>) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    visit(&path, texts);
                } else if path
                    .extension()
                    .is_some_and(|kind| kind == "rs" || kind == "js")
                {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let code = text.split("#[cfg(test)]").next().unwrap();
                    texts.push(code.to_string());
                }
            }
        }
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut texts = Vec::new();
        visit(&source, &mut texts);
        let known: Vec<_> = SOURCES[0].texts().into_keys().collect();
        let areas = SOURCES[0].areas.map(|(area, _)| format!("{area}."));
        let mut used = BTreeSet::new();
        for text in &texts {
            // Any quoted or templated word that starts like a key counts.
            let is_word = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
            for part in text.split(['"', '\'', '`', '{']).skip(1) {
                let word = part.split(|c| !is_word(c)).next().unwrap();
                if areas.iter().any(|area| word.starts_with(area.as_str()))
                    // These universe parameters share the gameplay translation prefix.
                    && !matches!(word,"gameplay.achievement_points_multiplier" | "gameplay.multiplier_schedule"
                        | "gameplay.overall_multiplier" | "gameplay.overall_production"
                        | "gameplay.overall_construction" | "gameplay.overall_research" | "gameplay.overall_fleet")
                    && !word.ends_with(['.', '_'])
                    && ![".js", ".rs", ".json", ".css"]
                        .iter()
                        .any(|kind| word.ends_with(kind))
                {
                    used.insert(word.to_string());
                }
            }
            // `shell.error.${code}` stands for every key with that start.
            for area in &areas {
                for (index, _) in text.match_indices(area.as_str()) {
                    let rest = &text[index..];
                    let end = rest
                        .find(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)))
                        .unwrap_or(rest.len());
                    if rest[end..].starts_with("${") {
                        used.remove(rest[..end].trim_end_matches('.'));
                        used.extend(
                            known
                                .iter()
                                .filter(|key| key.starts_with(&rest[..end]))
                                .cloned(),
                        );
                    }
                }
            }
        }
        used
    }

    fn placeholders(text: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        for part in text.split('{').skip(1) {
            found.insert(part.split('}').next().unwrap().to_string());
        }
        found
    }

    fn forms(message: &Message) -> Vec<&String> {
        match message {
            Message::Text(text) => vec![text],
            Message::Plural(forms) => forms.values().collect(),
        }
    }

    #[test]
    fn every_used_text_exists_and_every_text_is_used() {
        let used = used_keys();
        let english = SOURCES[0].texts();
        let missing: Vec<_> = used
            .iter()
            .filter(|key| !english.contains_key(*key))
            .collect();
        assert!(missing.is_empty(), "missing in locales/en-US: {missing:?}");
        let unused: Vec<_> = english
            .keys()
            .filter(|key| !key.starts_with("page.") && !used.contains(*key))
            .collect();
        assert!(unused.is_empty(), "no longer used: {unused:?}");
    }

    /// The literals of Rust or JavaScript code with the line each starts on.
    /// `${...}` in a template literal is left out and read as code itself.
    fn literals(code: &str) -> Vec<(String, String)> {
        fn line_at(code: &[char], at: usize) -> String {
            let start = code[..at]
                .iter()
                .rposition(|c| *c == '\n')
                .map_or(0, |i| i + 1);
            code[start..].iter().take_while(|c| **c != '\n').collect()
        }
        /// Reads code up to an unmatched `}` and returns where it stopped.
        fn read(code: &[char], mut at: usize, found: &mut Vec<(String, String)>) -> usize {
            let mut depth = 0;
            let mut before = ' ';
            while at < code.len() {
                let (start, c) = (at, code[at]);
                let next = code.get(at + 1).copied().unwrap_or(' ');
                at += 1;
                match c {
                    '/' if next == '/' => {
                        while at < code.len() && code[at] != '\n' {
                            at += 1;
                        }
                        continue;
                    }
                    '/' if next == '*' => {
                        at += 1;
                        while at < code.len() && !(code[at - 1] == '*' && code[at] == '/') {
                            at += 1;
                        }
                        at += 1;
                        continue;
                    }
                    // A regular expression, not a division.
                    '/' if "(,=:[!&|?{};".contains(before) => {
                        let mut class = false;
                        while code[at] != '/' || class {
                            match code[at] {
                                '\\' => at += 1,
                                '[' => class = true,
                                ']' => class = false,
                                _ => {}
                            }
                            at += 1;
                        }
                        at += 1;
                    }
                    '{' => depth += 1,
                    '}' if depth == 0 => return at,
                    '}' => depth -= 1,
                    // r#"..."# in Rust
                    'r' if next == '#' && !before.is_alphanumeric() => {
                        let marks = code[at..].iter().take_while(|c| **c == '#').count();
                        let end: Vec<char> = std::iter::once('"')
                            .chain(std::iter::repeat_n('#', marks))
                            .collect();
                        at += marks + 1;
                        let from = at;
                        while !code[at..].starts_with(&end) {
                            at += 1;
                        }
                        found.push((line_at(code, start), code[from..at].iter().collect()));
                        at += end.len();
                    }
                    // A Rust character or lifetime is no string.
                    '\'' if code.get(at + 1) == Some(&'\'') && next != '\\' => at += 2,
                    '"' | '\'' | '`' => {
                        let mut text = String::new();
                        while at < code.len() && code[at] != c {
                            if c == '\'' && code[at] == '\n' {
                                break;
                            }
                            if code[at] == '\\' {
                                at += 2;
                            } else if c == '`' && code[at..].starts_with(&['$', '{']) {
                                at = read(code, at + 2, found);
                            } else {
                                text.push(code[at]);
                                at += 1;
                            }
                        }
                        at += 1;
                        found.push((line_at(code, start), text));
                    }
                    _ => {}
                }
                if !c.is_whitespace() {
                    before = c;
                }
            }
            at
        }
        let code: Vec<char> = code.chars().collect();
        let mut found = Vec::new();
        read(&code, 0, &mut found);
        found
    }

    /// Words of a literal that a player would see and nobody could translate.
    fn hardcoded(literal: &str) -> Option<String> {
        let mut text = literal.to_string();
        for (open, close) in [("{", "}"), ("&", ";")] {
            while let Some(start) = text.find(open) {
                let Some(end) = text[start..].find(close) else {
                    break;
                };
                text.replace_range(start..start + end + 1, "");
            }
        }
        let is_words = |text: &str| {
            text.split(|c: char| !(c.is_alphabetic() || "@-".contains(c)))
                .any(|word| {
                    word.chars().count() > 1 && !word.starts_with('@') && word != "Universus"
                })
        };
        if !text.contains('<') {
            // Not HTML: a capital and a small letter begin a sentence or label.
            let mut letters = text.chars();
            let sentence = letters.next().is_some_and(char::is_uppercase)
                && letters.next().is_some_and(char::is_lowercase);
            return (sentence && is_words(&text)).then_some(text);
        }
        for part in text.split('<').skip(1) {
            let (tag, contents) = part.split_once('>').unwrap_or((part, ""));
            if is_words(contents) {
                return Some(contents.to_string());
            }
            for name in ["aria-label=\"", "title=\"", "placeholder=\"", "alt=\""] {
                let value = tag.split_once(name).map(|(_, rest)| rest.split('"').next());
                if let Some(Some(value)) = value.filter(|value| value.is_some_and(is_words)) {
                    return Some(value.to_string());
                }
            }
        }
        None
    }

    #[test]
    fn the_search_for_hardcoded_text_finds_it() {
        for code in [
            r##"let a = r#"<p>Log in</p>"#;"##,
            r##"format!(r#"<a title="Your fleet" href="{x}">{y}</a>"#)"##,
            "node.innerHTML = `<b>${t('shell.a')}</b> Attack`;",
            "node.innerHTML = `<b>${on ? `<i>Attack</i>` : ''}</b>`;",
            "notify({ text: 'Fleet sent.' });",
        ] {
            let found = literals(code);
            assert!(
                found.iter().any(|(_, text)| hardcoded(text).is_some()),
                "{code}"
            );
        }
        for code in [
            r##"let a = r#"<p class="lead">{{{{public.a}}}} &copy; Universus</p>"#;"##,
            "x.replace(/[\"'`]/g, '').textContent = t('shell.a'); // Say 'Hello'",
            "node.innerHTML = `<b class=\"on\">${escapeHtml(t('shell.a'))}</b>`;",
        ] {
            for (_, text) in literals(code) {
                assert_eq!(hardcoded(&text), None, "{code}");
            }
        }
    }

    /// The table of `locales/GLOSSARY.md`: a key and its name in every language.
    #[test]
    fn names_are_those_of_the_glossary() {
        let texts: Vec<_> = SOURCES.iter().map(Source::texts).collect();
        let mut seen = 0;
        let mut wrong = Vec::new();
        for row in include_str!("../locales/GLOSSARY.md").lines() {
            let cells: Vec<_> = row.trim_matches('|').split('|').map(str::trim).collect();
            if cells.len() != SOURCES.len() + 1 || !texts[0].contains_key(cells[0]) {
                continue;
            }
            seen += 1;
            for (source, (texts, name)) in SOURCES.iter().zip(texts.iter().zip(&cells[1..])) {
                let text = texts.get(cells[0]);
                // A soft hyphen says where a name may be broken and is no part of it.
                let is_same = matches!(text, Some(Message::Text(text)) if text.replace('\u{ad}', "") == *name);
                if !is_same {
                    wrong.push(format!("{} {}: {name} or {text:?}", source.tag, cells[0]));
                }
            }
        }
        assert!(seen > 90, "only {seen} names were found");
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// European Portuguese, never the Brazilian forms.
    #[test]
    fn portuguese_is_that_of_portugal() {
        const BRAZILIAN: &str = "aplicativo aplicativos arquivo arquivos baixar banido cadastro \
            cadastrar celular celulares compartilhar controle conosco contato contatos deletar \
            economizar equipe equipes fato gerenciar gerenciamento login mídia planejar registro \
            registros salvar salvo senha senhas tela telas você";
        const BEGINNINGS: [&str; 2] = ["usuári", "gerencia"];
        const TO_BE: [&str; 6] = ["está", "estás", "estão", "estamos", "estou", "estava"];
        let mut found = Vec::new();
        for (key, message) in SOURCES[1].texts() {
            for text in forms(&message) {
                let lower = text.to_lowercase();
                let words: Vec<_> = lower
                    .split(|c: char| !(c.is_alphabetic() || c == '-'))
                    .filter(|word| !word.is_empty())
                    .collect();
                let wrong = words.iter().any(|word| {
                    BRAZILIAN.split(' ').any(|form| form == *word)
                        || BEGINNINGS.iter().any(|start| word.starts_with(start))
                }) || words
                    .windows(2)
                    .any(|pair| TO_BE.contains(&pair[0]) && pair[1].ends_with("ndo"));
                if wrong {
                    found.push(format!("{key}: {text}"));
                }
            }
        }
        assert!(found.is_empty(), "Brazilian forms:\n{}", found.join("\n"));
    }

    /// Every page and script of both sites. The component gallery is for developers.
    #[test]
    fn no_page_has_hardcoded_text() {
        fn visit(directory: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                let kind = path.extension().unwrap_or_default();
                if path.is_dir() {
                    visit(&path, files);
                } else if (kind == "rs" || kind == "js")
                    // This file holds the names of the languages.
                    && !["gallery.rs", "gallery.js", "test_support.rs", "i18n.rs"]
                        .iter()
                        .any(|name| path.ends_with(name))
                {
                    files.push(path);
                }
            }
        }
        // Names of keys, headers and browser functions.
        const NAMES: [&str; 26] = [
            "Tab",
            "Id",
            // Outside the address of the staff site nothing tells that there is one.
            "Not found",
            "BroadcastChannel",
            "InvalidStateError",
            "SecurityError",
            "NotAllowedError",
            "NotSupportedError",
            "AbortError",
            "TimeoutError",
            "TypeError",
            "EncodingError",
            "Arrow",
            "Escape",
            "Enter",
            "ArrowDown",
            "ArrowUp",
            "ArrowRight",
            "ArrowLeft",
            "Home",
            "End",
            "Accept",
            "Content-Type",
            "Retry-After",
            "Authorization: Bearer …",
            "Authorization:${UNIVERSUS_AUTH}",
        ];
        // Messages for developers, and the names of pages in the code.
        const NOT_SHOWN: [&str; 15] = [
            // Names of companies, browsers and systems.
            "const GATEWAYS = ",
            " = find([['",
            "expect(",
            "panic!(",
            "tracing::",
            "console.error",
            "write_str(",
            "public(\"/",
            "page(\"/account",
            "title: \"",
            "view: \"",
            "\" => \"",
            "\" => Some(",
            "source!(",
            "proxy_error(",
        ];
        // Refusals for tools, all with a code: see `proxy_error` and `coded_error`.
        const FOR_TOOLS: [&str; 2] = ["proxy.rs", "mcp_relay.rs"];
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        // The staff site has texts of its own, and the same rule.
        let admin = source.join("../../app-admin-web/src");
        let mut files = Vec::new();
        visit(&source, &mut files);
        visit(&admin, &mut files);
        files.retain(|path| !FOR_TOOLS.iter().any(|name| path.ends_with(name)));
        assert!(files.len() > 55, "only {} files were read", files.len());
        let mut hidden = Vec::new();
        for file in files {
            let text = std::fs::read_to_string(&file)
                .unwrap()
                .replace("\r\n", "\n");
            let code = text.split("#[cfg(test)]\nmod ").next().unwrap();
            for (line, literal) in literals(code) {
                if NAMES.contains(&literal.as_str())
                    || NOT_SHOWN.iter().any(|call| line.contains(call))
                {
                    continue;
                }
                if let Some(words) = hardcoded(&literal) {
                    hidden.push(format!("{}: {words:?} in {}", file.display(), line.trim()));
                }
            }
        }
        assert!(
            hidden.is_empty(),
            "use a text from locales/:\n{}",
            hidden.join("\n")
        );
    }

    #[test]
    fn a_missing_translation_is_shown_in_english() {
        let english = default_locale();
        assert_eq!(english.tag, "en-US");
        let tags: Vec<_> = offered(false).iter().map(|locale| locale.tag).collect();
        assert_eq!(tags, ["en-US", "pt-PT", "es-ES", "fr-FR", "de-DE", "it-IT"]);
        for (source, locale) in SOURCES.iter().zip(all()) {
            let own = source.texts();
            assert_eq!(locale.texts.len(), english.texts.len());
            for (key, message) in &locale.texts {
                assert_eq!(message, own.get(key).unwrap_or(&english.texts[key]));
                assert!(forms(message).iter().all(|text| !text.is_empty()), "{key}");
            }
        }
        // Every language is complete now, so take one text away.
        let mut texts = SOURCES[4].texts();
        texts.remove("shell.login");
        assert_eq!(complete(&mut texts, &english.texts), ["shell.login"]);
        assert_eq!(texts["shell.login"], english.texts["shell.login"]);
    }

    #[test]
    fn no_text_is_missing_in_any_language() {
        let english = SOURCES[0].texts();
        for source in SOURCES {
            let missing = complete(&mut source.texts(), &english);
            assert!(missing.is_empty(), "{}: {missing:?}", source.tag);
        }
    }

    #[test]
    fn every_page_has_a_title_and_every_title_a_page() {
        let pages: BTreeSet<_> = crate::pages::routes()
            .iter()
            .map(|entry| page_key(entry.path))
            .collect();
        let titles: BTreeSet<_> = SOURCES[0]
            .texts()
            .into_keys()
            .filter(|key| key.starts_with("page."))
            .collect();
        assert_eq!(pages, titles);
    }

    #[test]
    fn keys_belong_to_their_area_and_appear_once() {
        for source in SOURCES {
            let mut seen = BTreeSet::new();
            for (area, json) in source.areas {
                let texts: serde_json::Map<String, serde_json::Value> =
                    serde_json::from_str(json).unwrap();
                for key in texts.keys() {
                    assert!(
                        key.starts_with(&format!("{area}.")) || key.starts_with("page."),
                        "{}/{area}.json: {key}",
                        source.tag
                    );
                    assert!(seen.insert(key.clone()), "{}: {key} twice", source.tag);
                }
            }
        }
    }

    #[test]
    fn translations_match_the_english_texts() {
        let english = SOURCES[0].texts();
        for source in &SOURCES[1..] {
            for (key, message) in source.texts() {
                let original = english
                    .get(&key)
                    .unwrap_or_else(|| panic!("{}: {key} is not in en-US", source.tag));
                assert_eq!(
                    matches!(original, Message::Text(_)),
                    matches!(message, Message::Text(_)),
                    "{}: {key} is plural in one language only",
                    source.tag
                );
                let expected: BTreeSet<_> = forms(original)
                    .into_iter()
                    .flat_map(|text| placeholders(text))
                    .collect();
                let actual: BTreeSet<_> = forms(&message)
                    .into_iter()
                    .flat_map(|text| placeholders(text))
                    .collect();
                assert_eq!(expected, actual, "{}: placeholders of {key}", source.tag);
            }
        }
    }

    #[test]
    fn plurals_have_the_categories_of_their_language() {
        for source in SOURCES {
            // CLDR: these four also have a form for millions.
            let wanted: &[&str] = match &source.tag[..2] {
                "en" | "de" => &["one", "other"],
                "pt" | "es" | "fr" | "it" => &["many", "one", "other"],
                other => panic!("add the plural categories of {other}"),
            };
            for (key, message) in source.texts() {
                if let Message::Plural(forms) = message {
                    let found: Vec<_> = forms.keys().map(String::as_str).collect();
                    assert_eq!(found, wanted, "{}: {key}", source.tag);
                }
            }
        }
    }

    #[test]
    fn the_saved_choice_wins_over_the_browser() {
        let headers = |cookie: Option<&str>, accept: Option<&str>| {
            let mut headers = HeaderMap::new();
            if let Some(cookie) = cookie {
                headers.insert(COOKIE, cookie.parse().unwrap());
            }
            if let Some(accept) = accept {
                headers.insert(ACCEPT_LANGUAGE, accept.parse().unwrap());
            }
            headers
        };
        for (cookie, accept, expected) in [
            (None, None, "en-US"),
            (Some("universus_lang=de-DE"), Some("fr"), "de-DE"),
            (Some("universus_lang=xx"), Some("fr-CA"), "fr-FR"),
            (Some("universus_lang=en-XA"), None, "en-US"),
            (None, Some("ja, it;q=0.4, es;q=0.9"), "es-ES"),
            (None, Some("pt-BR"), "pt-PT"),
            (None, Some("en-GB, de;q=0.8"), "en-US"),
            (None, Some("de;q=0, fr;q=broken, *"), "en-US"),
        ] {
            assert_eq!(
                negotiate(&headers(cookie, accept), false).tag,
                expected,
                "{cookie:?} {accept:?}"
            );
        }
    }

    #[test]
    fn templates_escape_texts_and_leave_unknown_values_alone() {
        let locale = Locale {
            tag: "test",
            name: "Test",
            texts: BTreeMap::from([(
                "shell.example".to_string(),
                Message::Text("<b> {name} & {other}".to_string()),
            )]),
        };
        assert_eq!(
            locale.render("<p>{{shell.example}}</p>{{"),
            "<p>&lt;b&gt; {name} &amp; {other}</p>{{"
        );
        assert_eq!(
            locale.format("shell.example", &[("name", "Ann")]),
            "<b> Ann & {other}"
        );
    }

    #[test]
    fn the_pseudo_language_keeps_placeholders() {
        assert_eq!(pseudo("Hi {name}"), "⟦Hî {name}~~~⟧");
    }
}
