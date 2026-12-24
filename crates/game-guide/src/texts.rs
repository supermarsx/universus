//! The texts of the guide, part of the program.

use std::collections::BTreeMap;

pub(crate) struct Texts {
    pub(crate) tag: &'static str,
    /// Lines `key = text` for tables and groups.
    words: &'static str,
    /// Lines `chapter = words` that players look for and the chapter does not
    /// say. Only the search knows them.
    search: &'static str,
    /// Id and source of each chapter.
    pub(crate) chapters: &'static [(&'static str, &'static str)],
}

macro_rules! texts {
    ($tag:literal) => {
        texts!($tag: "first-steps" "resources" "buildings" "research" "ships" "defences"
            "fleets" "espionage" "battles" "moons" "expeditions" "colonies" "alliances"
            "joint-attacks" "market" "messages" "protection" "vacation" "rankings"
            "dark-matter" "account" "assistants" "privacy" "fair-play" "appeals" "words")
    };
    ($tag:literal: $($chapter:literal)+) => {
        Texts {
            tag: $tag,
            words: include_str!(concat!("../text/", $tag, "/tables.txt")),
            search: include_str!(concat!("../text/", $tag, "/search.txt")),
            chapters: &[
                $(($chapter, include_str!(concat!("../text/", $tag, "/", $chapter, ".txt")))),+
            ],
        }
    };
}

/// In the order of [`crate::LANGUAGES`].
pub(crate) static TEXTS: &[Texts] = &[
    texts!("en-US"),
    texts!("pt-PT"),
    texts!("es-ES"),
    texts!("fr-FR"),
    texts!("de-DE"),
    texts!("it-IT"),
];

impl Texts {
    pub(crate) fn words(&self) -> BTreeMap<&'static str, &'static str> {
        lines(self.words).collect()
    }

    pub(crate) fn search(&self) -> Vec<(&'static str, &'static str)> {
        lines(self.search).collect()
    }
}

fn lines(text: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
    text.lines()
        .filter_map(|line| line.trim_end().split_once(" = "))
}
