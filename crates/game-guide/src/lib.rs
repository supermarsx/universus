#![forbid(unsafe_code)]

//! The guides, and the one generator of the pages that show them.
//!
//! The guide for players has one text per chapter and language in `text/`,
//! filled with the names of the game and the numbers of its rules. How such a
//! text is written is explained in `markup.rs`. `docs/player-guide` is the
//! English one as Markdown, written by the test `the_repository_has_the_guide`
//! of `app-web-frontend`. The other guides are Markdown in the repository;
//! `books.rs` lists them.
//!
//! `site.rs` is the layout with sidebar and search. The player site shows the
//! guide for players at `/help`, the admin site those for staff at `/guide`,
//! and `examples/build-guides.rs` writes all of them as files for any web
//! server.

pub mod books;
mod facts;
pub mod markdown;
mod markup;
mod numbers;
mod plan;
mod search;
pub mod site;
mod tables;
mod texts;

use std::cell::RefCell;

pub use facts::{Fact, Show, Source, EXPEDITIONS, FACTS, POSITIONS, TEMPERATURE_RANGE};
pub use markup::{escape, Table, Target, Text};
pub use plan::{play, Done, Step, FIRST_DAY};
pub use tables::{expeditions, planets, TABLES, WORLDS};

use numbers::Numbers;
use texts::TEXTS;

/// The languages, English first.
pub const LANGUAGES: [&str; 6] = ["en-US", "pt-PT", "es-ES", "fr-FR", "de-DE", "it-IT"];

/// The chapters by group, in reading order.
pub const GROUPS: &[(&str, &[&str])] = &[
    (
        "begin",
        &["first-steps", "resources", "buildings", "research"],
    ),
    (
        "fly",
        &["ships", "defences", "fleets", "espionage", "battles"],
    ),
    ("beyond", &["moons", "expeditions", "colonies"]),
    (
        "together",
        &["alliances", "joint-attacks", "market", "messages"],
    ),
    (
        "standing",
        &["protection", "vacation", "rankings", "dark-matter"],
    ),
    (
        "account",
        &["account", "assistants", "privacy", "fair-play", "appeals"],
    ),
    ("look-up", &["words"]),
];

pub fn chapters() -> impl Iterator<Item = &'static str> {
    GROUPS
        .iter()
        .flat_map(|(_, chapters)| chapters.iter().copied())
}

/// Where a text gets its names, numbers and tables from.
pub struct Lookup<'a> {
    pub name: &'a dyn Fn(&str) -> Option<String>,
    /// The number as text, and whether it is the usual value of a setting.
    pub fact: &'a dyn Fn(&str) -> Option<(String, bool)>,
    pub table: &'a dyn Fn(&str) -> Option<Table>,
}

/// Reads one text. The error lists everything that is wrong with it.
pub fn read(source: &str, lookup: &Lookup<'_>) -> Result<Text, Vec<String>> {
    markup::read(source, lookup)
}

/// A table for a guide of another program.
pub fn table(caption: String, head: Vec<String>, rows: Vec<Vec<String>>) -> Table {
    Table {
        caption,
        head,
        rows,
        portraits: Vec::new(),
    }
}

/// Where a link leads in the Markdown files of a guide. Pages of the game have
/// no address there. GitHub makes the id of a section from its heading.
pub fn file_address(guide: &Guide, target: &Target) -> Option<String> {
    match target {
        Target::Page(_) => None,
        Target::Document(name) => Some(name.clone()),
        Target::Chapter(id, section) => {
            let mut address = format!("{id}.md");
            if let Some(section) = section {
                let text = &guide.chapter(id)?.text;
                let (_, heading) = text.sections().find(|(id, _)| id == section)?;
                address.push('#');
                address.push_str(&heading_id(heading));
            }
            Some(address)
        }
    }
}

/// The id that GitHub gives a heading.
pub fn heading_id(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || "_-".contains(*c))
        .collect::<String>()
        .trim()
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .collect()
}

#[derive(Debug)]
pub struct Chapter {
    pub id: &'static str,
    pub text: Text,
    /// Words that only the search knows.
    more: &'static str,
}

/// The guide in one language.
#[derive(Debug)]
pub struct Guide {
    pub chapters: Vec<Chapter>,
    /// Headings of [`GROUPS`], in the same order.
    pub groups: Vec<String>,
}

impl Guide {
    /// `text` gives the text of a key of the player site.
    pub fn new(tag: &str, text: &dyn Fn(&str) -> Option<String>) -> Result<Self, Vec<String>> {
        let Some(source) = TEXTS.iter().find(|texts| texts.tag == tag) else {
            return Err(vec![format!("there is no guide in {tag}")]);
        };
        let numbers = Numbers::of(tag);
        let words = source.words();
        let missing = RefCell::new(Vec::new());
        let name = |key: &str| {
            let found = match key.strip_prefix("help.") {
                Some(word) => words.get(word).map(|word| (*word).to_string()),
                None => name_of(key, text),
            };
            if found.is_none() {
                missing
                    .borrow_mut()
                    .push(format!("{tag}: no text for {key}"));
            }
            found
        };
        let fact = |name: &str| {
            let fact = facts::find(name)?;
            let value = fact.value();
            let shown = match fact.show {
                Show::Number => numbers.decimal(value),
                Show::Percent => numbers.percent(value),
                Show::Time => numbers.time(value as i64),
            };
            Some((shown, fact.is_setting()))
        };
        let maker = tables::Maker {
            // A missing text is in the list above.
            text: &|key| name(key).unwrap_or_default(),
            numbers,
        };
        let lookup = Lookup {
            name: &name,
            fact: &fact,
            table: &|name| maker.table(name),
        };
        let mut wrong = Vec::new();
        let mut chapters = Vec::new();
        let more = source.search();
        for (id, source) in source.chapters {
            match markup::read(source, &lookup) {
                Ok(text) => {
                    let more = more.iter().find(|(of, _)| of == id).map(|(_, more)| *more);
                    if more.is_none() {
                        wrong.push(format!("{tag}/search: nothing for {id}"));
                    }
                    let more = more.unwrap_or_default();
                    chapters.push(Chapter { id, text, more });
                }
                Err(errors) => {
                    wrong.extend(errors.iter().map(|error| format!("{tag}/{id}: {error}")));
                }
            }
        }
        let groups = GROUPS
            .iter()
            .map(|(group, _)| name(&format!("help.group.{group}")).unwrap_or_default())
            .collect();
        wrong.append(&mut missing.borrow_mut());
        if wrong.is_empty() {
            Ok(Self { chapters, groups })
        } else {
            Err(wrong)
        }
    }

    pub fn chapter(&self, id: &str) -> Option<&Chapter> {
        self.chapters.iter().find(|chapter| chapter.id == id)
    }

    /// The chapters before and after one.
    pub fn neighbours(&self, id: &str) -> (Option<&Chapter>, Option<&Chapter>) {
        let at = self.chapters.iter().position(|chapter| chapter.id == id);
        let beside = |step: isize| self.chapters.get(at?.checked_add_signed(step)?);
        (beside(-1), beside(1))
    }

    /// The guide for the reading site. `note` explains the mark at the usual
    /// value of a setting, and `page` gives the address of a page of the game.
    pub fn book(
        &self,
        tag: &str,
        title: &str,
        lead: &str,
        note: &str,
        page: &dyn Fn(&str) -> Option<String>,
        portrait: &dyn Fn(&str) -> String,
    ) -> site::Book {
        let address = |target: &Target| match target {
            Target::Chapter(id, None) => Some(format!("{}player/{id}", site::SCHEME)),
            Target::Chapter(id, Some(section)) => {
                Some(format!("{}player/{id}#{section}", site::SCHEME))
            }
            Target::Page(path) => page(path),
            Target::Document(_) => None,
        };
        let page_of = |chapter: &Chapter| site::Page {
            id: format!("player/{}", chapter.id),
            title: chapter.text.title.clone(),
            summary: chapter.text.summary.clone(),
            html: chapter.text.illustrated(&address, Some(portrait)),
            note: (chapter.text.has_settings()).then(|| format!("* {note}")),
            sections: chapter
                .text
                .sections()
                .map(|(id, heading)| site::Section {
                    level: 2,
                    id: id.to_string(),
                    heading: heading.to_string(),
                })
                .collect(),
            entries: search::entries(&chapter.text, chapter.more),
        };
        let groups = GROUPS.iter().zip(&self.groups);
        site::Book {
            id: "player".to_string(),
            title: title.to_string(),
            lead: lead.to_string(),
            language: tag.to_string(),
            groups: groups
                .map(|((_, chapters), title)| site::Group {
                    title: title.clone(),
                    pages: chapters
                        .iter()
                        .filter_map(|id| self.chapter(id))
                        .map(page_of)
                        .collect(),
                })
                .collect(),
        }
    }
}

/// `recycler` is the name of the ship, `about.recycler` what it is for,
/// `mission.attack` a mission; everything else is a key of the site.
fn name_of(key: &str, text: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(thing) = key.strip_prefix("about.") {
        return ["unit", "building", "tech"]
            .iter()
            .find_map(|kind| text(&format!("gameplay.{kind}_about.{thing}")));
    }
    if let Some(mission) = key.strip_prefix("mission.") {
        return text(&format!("gameplay.mission.{mission}"));
    }
    if key.contains('.') {
        return text(key);
    }
    [
        "gameplay.unit",
        "gameplay.building",
        "gameplay.tech",
        "shell.resource",
    ]
    .iter()
    .find_map(|kind| text(&format!("{kind}.{key}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Keys stand for the texts, which the player site has.
    fn guide(tag: &str) -> Guide {
        Guide::new(tag, &|key| Some(key.to_string())).unwrap_or_else(|wrong| {
            panic!("{}", wrong.join("\n"));
        })
    }

    #[test]
    fn every_chapter_exists_in_every_language() {
        let tags: Vec<_> = TEXTS.iter().map(|texts| texts.tag).collect();
        assert_eq!(tags, LANGUAGES);
        let expected: Vec<_> = chapters().collect();
        for tag in LANGUAGES {
            let ids: Vec<_> = guide(tag).chapters.iter().map(|it| it.id).collect();
            assert_eq!(ids, expected, "{tag}");
        }
    }

    /// Two languages tell the same: sections, numbers, names, links, tables
    /// and the number of paragraphs and list entries.
    #[test]
    fn a_translation_leaves_nothing_out() {
        fn marks(source: &str) -> Vec<String> {
            let mut marks = BTreeSet::new();
            for (open, close) in [('{', '}'), ('<', '>')] {
                for part in source.split(open).skip(1) {
                    marks.insert(format!("{open}{}", part.split(close).next().unwrap()));
                }
            }
            for part in source.split("](").skip(1) {
                marks.insert(format!("]({}", part.split(')').next().unwrap()));
            }
            marks.into_iter().collect()
        }
        fn shape(source: &str) -> Vec<String> {
            source
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| match line.split(' ').next().unwrap() {
                    "##" => line.split(' ').take(2).collect::<Vec<_>>().join(" "),
                    word if word.starts_with('@') => word.to_string(),
                    word if ["#", ">", "-", "!"].contains(&word) => word.to_string(),
                    word if word.ends_with('.') && word.as_bytes()[0].is_ascii_digit() => {
                        "1.".to_string()
                    }
                    _ => "paragraph".to_string(),
                })
                .collect()
        }
        let mut wrong = Vec::new();
        let english = &TEXTS[0];
        for texts in &TEXTS[1..] {
            let tag = texts.tag;
            let keys = |texts: &texts::Texts| texts.words().into_keys().collect::<Vec<_>>();
            if keys(texts) != keys(english) {
                wrong.push(format!("{tag}/tables: other keys"));
            }
            for ((id, source), (_, original)) in texts.chapters.iter().zip(english.chapters) {
                let (mut mine, mut theirs) = (shape(source), shape(original));
                if *id == "words" {
                    // Sorted by the alphabet of the language.
                    mine.sort();
                    theirs.sort();
                }
                if mine != theirs {
                    wrong.push(format!("{tag}/{id}: other sections, paragraphs or lists"));
                }
                if marks(source) != marks(original) {
                    let (mine, theirs) = (marks(source), marks(original));
                    let missing: Vec<_> = theirs.iter().filter(|it| !mine.contains(it)).collect();
                    let more: Vec<_> = mine.iter().filter(|it| !theirs.contains(it)).collect();
                    wrong.push(format!(
                        "{tag}/{id}: without {missing:?}, but with {more:?}"
                    ));
                }
                if source == original {
                    wrong.push(format!("{tag}/{id}: not translated"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn links_lead_to_chapters_and_sections() {
        for tag in LANGUAGES {
            let guide = guide(tag);
            for chapter in &guide.chapters {
                for target in chapter.text.targets() {
                    match target {
                        Target::Chapter(id, section) => {
                            let found = guide
                                .chapter(id)
                                .unwrap_or_else(|| panic!("{tag}/{}: no chapter {id}", chapter.id));
                            if let Some(section) = section {
                                assert!(
                                    found.text.sections().any(|(id, _)| id == section),
                                    "{tag}/{}: no section {id}#{section}",
                                    chapter.id
                                );
                            }
                        }
                        // The player site tests these.
                        Target::Page(_) => {}
                        Target::Document(name) => panic!("{tag}/{}: {name}", chapter.id),
                    }
                }
                let ids: Vec<_> = chapter.text.sections().map(|(id, _)| id).collect();
                let unique: BTreeSet<_> = ids.iter().collect();
                assert_eq!(ids.len(), unique.len(), "{tag}/{}", chapter.id);
            }
        }
    }

    /// Other parts of the game link to these. Add, but do not rename.
    #[test]
    fn addresses_that_others_use_stay() {
        let guide = guide("en-US");
        for (chapter, section) in [
            ("resources", "production"),
            ("resources", "energy"),
            ("resources", "storage"),
        ] {
            let text = &guide.chapter(chapter).unwrap().text;
            assert!(
                text.sections().any(|(id, _)| id == section),
                "{chapter}#{section}"
            );
        }
    }

    /// What is typed by hand grows old. Small numbers are written as words;
    /// years, versions and examples do not occur.
    #[test]
    fn no_text_has_a_number_of_its_own() {
        let mut wrong = Vec::new();
        for texts in TEXTS {
            let tag = texts.tag;
            for (id, source) in texts.chapters {
                for (index, line) in source.lines().enumerate() {
                    let mut text = line.trim();
                    if let Some((number, rest)) = text.split_once(". ") {
                        if number.bytes().all(|byte| byte.is_ascii_digit()) {
                            text = rest;
                        }
                    }
                    let mut depth = 0;
                    for character in text.chars() {
                        match character {
                            '{' | '<' | '(' => depth += 1,
                            '}' | '>' | ')' => depth -= 1,
                            '0'..='9' if depth == 0 => {
                                wrong.push(format!("{tag}/{id}:{}: {line}", index + 1));
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Whoever cheats must not learn here how he is found (ANT-020).
    #[test]
    fn the_guide_tells_no_threshold_of_the_checks() {
        for fact in FACTS {
            if let Source::Setting(key, _) = fact.source {
                for secret in ["antiabuse", "anticheat", "limits.", "security"] {
                    assert!(!key.contains(secret), "{key}");
                }
            }
        }
    }

    #[test]
    fn every_number_table_and_word_is_used() {
        let english: String = TEXTS[0].chapters.iter().map(|(_, text)| *text).collect();
        for fact in FACTS {
            // The plan of the first day begins with it; the text says "none".
            assert!(
                fact.name == "start_deuterium" || english.contains(&format!("{{{}}}", fact.name)),
                "nothing tells {}",
                fact.name
            );
        }
        let used = RefCell::new(BTreeSet::new());
        let maker = tables::Maker {
            text: &|key| {
                used.borrow_mut().insert(key.to_string());
                key.to_string()
            },
            numbers: Numbers::of("en-US"),
        };
        for table in TABLES {
            assert!(
                english
                    .lines()
                    .any(|line| line.strip_prefix('@') == Some(*table)),
                "nothing shows {table}"
            );
            assert!(maker.table(table).is_some(), "{table}");
        }
        for word in TEXTS[0].words().into_keys() {
            assert!(
                word.starts_with("group.") || used.borrow().contains(&format!("help.{word}")),
                "no table uses {word}"
            );
        }
    }

    /// The kinds that the server tells the pages (IMG-037). Another test finds
    /// that each has a name and a description in every language.
    #[test]
    fn the_guide_describes_every_type_of_planet() {
        assert_eq!(
            WORLDS,
            game_planet_visuals::WorldKind::ALL.map(|kind| kind.key())
        );
    }

    #[test]
    fn the_first_day_can_be_played_in_a_day() {
        let day = play(FIRST_DAY).expect("every step begins some time");
        assert_eq!(day.len(), FIRST_DAY.len());
        assert!(day.windows(2).all(|two| two[0].starts <= two[1].starts));
        let end = day.iter().map(|done| done.ends).max().unwrap();
        assert!(end < 24 * 3_600, "it ends after {} h", end / 3_600);
    }

    #[test]
    fn mistakes_in_a_text_are_named() {
        let lookup = Lookup {
            name: &|key| (key == "known").then(|| "Known".to_string()),
            fact: &|key| (key == "five").then(|| ("5".to_string(), true)),
            table: &|_| None,
        };
        let text = read(
            "# A <known>\n> B\n\n## #x C\nIt is **{five}** & [x](y#z).\n",
            &lookup,
        );
        let html = text.unwrap().html(&|_| Some("/y".to_string()));
        assert_eq!(
            html,
            "<h2 id=\"x\">C</h2>\n<p>It is <strong>5</strong> &amp; <a href=\"/y\">x</a>.</p>"
        );
        for (source, error) in [
            ("# A\n> B\n<what>", "line 3: there is no name what"),
            ("# A\n> B\n{what}", "line 3: there is no number what"),
            ("# A\n> B\n@what", "line 3: there is no table what"),
            ("# A\n> B\n**what", "line 3: ** without its end"),
            ("# A", "a title or a summary is missing"),
        ] {
            assert_eq!(read(source, &lookup).unwrap_err(), [error]);
        }
    }
}
