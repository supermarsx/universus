//! Rules of the chat (CHT-001 to CHT-010): channels, lines and the keyword filter.
//!
//! Text is plain text and is escaped where it is shown. Which characters a line
//! may hold is decided by `game_messaging`, as for private messages.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use serde::Serialize;
use unicode_normalization::char::{decompose_compatible, is_combining_mark};

/// Lines loaded when a channel is opened (CHT-003).
pub const HISTORY_PAGE: i64 = 50;
pub const MAX_HISTORY_PAGE: i64 = 100;
/// Earlier lines a moderator sees with a reported one.
pub const REPORT_CONTEXT_LINES: i64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatChannelKind {
    Global,
    Trade,
    Help,
    Alliance,
}

impl ChatChannelKind {
    pub const ALL: [Self; 4] = [Self::Global, Self::Trade, Self::Help, Self::Alliance];

    pub fn key(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Trade => "trade",
            Self::Help => "help",
            Self::Alliance => "alliance",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }
}

/// One line as players receive it, over HTTP and live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatLine {
    pub id: i64,
    pub channel_id: i32,
    pub author_id: i32,
    pub author: String,
    /// Currently equipped cosmetic code, shared with mention suggestions.
    pub avatar: Option<String>,
    pub text: String,
    pub sent_at: String,
    pub edited_at: Option<String>,
    /// Reference only. No duplicate of text that might be deleted or hidden.
    pub reply_to_id: Option<i32>,
    pub staff_badge: Option<String>,
    pub reactions: BTreeMap<String, i64>,
    pub my_reactions: Vec<String>,
}

/// The text of a line, trimmed. One line of 1 to `max_chars` characters.
pub fn check_line(value: &str, max_chars: usize) -> Result<String, String> {
    let text = game_messaging::check_body(value)?;
    if text.contains(['\n', '\t']) {
        return Err("A chat line cannot contain line breaks or tabs".to_string());
    }
    if text.chars().count() > max_chars {
        return Err(format!("A line must not exceed {max_chars} characters"));
    }
    Ok(text)
}

/// What happens to a line with a blocked word (CHT-005).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterAction {
    Hide,
    Refuse,
    Report,
}

impl FilterAction {
    pub fn parse(key: &str) -> Option<Self> {
        match key {
            "hide" => Some(Self::Hide),
            "refuse" => Some(Self::Refuse),
            "report" => Some(Self::Report),
            _ => None,
        }
    }
}

/// Finds blocked words as whole words, whatever their case and accents.
#[derive(Debug, Clone, Default)]
pub struct WordFilter {
    words: Vec<Vec<char>>,
}

impl WordFilter {
    /// Lists by language. All of them apply to every line, because nobody says in
    /// which language they write.
    pub fn new(lists: &BTreeMap<String, Vec<String>>) -> Self {
        Self {
            words: lists
                .values()
                .flatten()
                .map(|word| {
                    let word = fold(word.trim()).into_iter().map(|(letter, _)| letter);
                    word.collect::<Vec<_>>()
                })
                .filter(|word| !word.is_empty())
                .collect(),
        }
    }

    pub fn matches(&self, text: &str) -> bool {
        !self.find(text).is_empty()
    }

    /// The text with an asterisk for each character of a blocked word.
    pub fn hide(&self, text: &str) -> String {
        let found = self.find(text);
        text.chars()
            .enumerate()
            .map(|(index, character)| {
                let hidden = found
                    .iter()
                    .any(|(first, last)| (*first..=*last).contains(&index));
                if hidden {
                    '*'
                } else {
                    character
                }
            })
            .collect()
    }

    /// First and last character of each blocked word.
    fn find(&self, text: &str) -> Vec<(usize, usize)> {
        let letters = fold(text);
        let is_word_letter = |index: usize| {
            letters
                .get(index)
                .is_some_and(|(letter, _)| letter.is_alphanumeric())
        };
        let mut found = Vec::new();
        for word in &self.words {
            for start in 0..letters.len() {
                let end = start + word.len();
                if end <= letters.len()
                    && letters[start..end]
                        .iter()
                        .map(|(letter, _)| letter)
                        .eq(word)
                    && (start == 0 || !is_word_letter(start - 1))
                    && !is_word_letter(end)
                {
                    found.push((letters[start].1, letters[end - 1].1));
                }
            }
        }
        found
    }
}

/// Lower-case letters without accents, each with the number of the character it
/// comes from. Characters nobody sees are left out, so they cannot split a word.
fn fold(text: &str) -> Vec<(char, usize)> {
    let mut letters = Vec::new();
    for (index, character) in text.chars().enumerate() {
        if matches!(character, '\u{00AD}' | '\u{034F}' | '\u{200C}' | '\u{200D}') {
            continue;
        }
        decompose_compatible(character, |part| {
            for part in part.to_lowercase() {
                if !is_combining_mark(part) && !matches!(part, '\u{FE00}'..='\u{FE0F}') {
                    letters.push((part, index));
                }
            }
        });
    }
    letters
}

#[cfg(test)]
mod tests {
    #[test]
    fn in_game_references_survive_plain_text_validation() {
        let line = "@Lyra meet at [1:207:6] in [universe:3]";
        assert_eq!(super::check_line(line, 200).unwrap(), line);
        assert!(super::check_line("[universe:3] https://example.com", 200).is_err());
    }

    use super::*;

    fn filter(words: &[(&str, &[&str])]) -> WordFilter {
        WordFilter::new(
            &words
                .iter()
                .map(|(language, words)| {
                    let words = words.iter().map(|word| word.to_string()).collect();
                    (language.to_string(), words)
                })
                .collect(),
        )
    }

    #[test]
    fn lines_have_text_a_limit_and_no_breaks() {
        assert_eq!(check_line("  hello  ", 5).unwrap(), "hello");
        assert_eq!(check_line("<b>&", 10).unwrap(), "<b>&");
        assert!(check_line("éééééé", 5).is_err());
        assert_eq!(check_line("ééééé", 5).unwrap(), "ééééé");
        for refused in ["", "   ", "\u{200D}", "a\nb", "a\tb", "a\u{202E}b", "a\0b"] {
            assert!(check_line(refused, 100).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn cht_005_the_filter_ignores_case_and_accents() {
        let filter = filter(&[("en-US", &["Dreck"]), ("pt-PT", &["maçã podre"])]);
        for blocked in [
            "dreck",
            "So ein DRECK!",
            "Dréck",
            "Dre\u{0301}ck",
            "dr\u{200D}eck",
            "ｄｒｅｃｋ",
            "uma MACA PODRE",
        ] {
            assert!(filter.matches(blocked), "{blocked}");
        }
        for allowed in ["", "drecks", "undreck", "maca", "podre maca"] {
            assert!(!filter.matches(allowed), "{allowed}");
        }
        assert!(!WordFilter::default().matches("dreck"));
        assert!(!super::tests::filter(&[("en-US", &["", " "])]).matches("any text"));
    }

    #[test]
    fn hidden_words_leave_the_rest_unchanged() {
        let filter = filter(&[("en-US", &["dreck", "ass"])]);
        assert_eq!(
            filter.hide("Ä Dréck, class ASS ß dreck"),
            "Ä *****, class *** ß *****"
        );
        assert_eq!(filter.hide("Dre\u{0301}ck"), "******");
        assert_eq!(filter.hide("nothing"), "nothing");
    }

    #[test]
    fn keys_parse_back() {
        for kind in ChatChannelKind::ALL {
            assert_eq!(ChatChannelKind::parse(kind.key()), Some(kind));
        }
        assert_eq!(ChatChannelKind::parse("combat"), None);
    }
}
