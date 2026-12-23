//! What may leave the game when a language model is asked (ANT-015).

use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

/// `player_A` for the first, `player_B` for the second, and so on.
pub fn pseudonym(index: usize) -> String {
    let letter = char::from(b'A' + (index % 26) as u8);
    match index / 26 {
        0 => format!("player_{letter}"),
        round => format!("player_{letter}{round}"),
    }
}

/// The numbers and yes-or-no answers of the evidence. Anything in words stays
/// here, whatever a rule may write one day.
pub fn plain_evidence(evidence: &Value) -> Value {
    Value::Object(
        evidence
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, value)| {
                (value.is_number() || value.is_boolean()) && !name.to_lowercase().ends_with("id")
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect::<Map<_, _>>(),
    )
}

const REMOVED: &str = "[removed]";

// The lists below are compared with `key_of`: lower case, no accents, letters and
// digits only. They cover the six languages of the game.

/// A name follows, however it is written.
const NAME_FOLLOWS: &[&[&str]] = &[
    &["my", "name", "is"],
    &["my", "name", "s"],
    &["my", "names"],
    &["call", "me"],
    &["name"],
    &["mein", "name", "ist"],
    &["ich", "heiße"],
    &["ich", "heisse"],
    &["heiße", "ich"],
    &["heisse", "ich"],
    &["me", "llamo"],
    &["mi", "nombre", "es"],
    &["je", "mappelle"],
    &["je", "m", "appelle"],
    &["mon", "nom", "est"],
    &["meu", "nome", "e"],
    &["chamome"],
    &["me", "chamo"],
    &["mi", "chiamo"],
    &["mio", "nome", "e"],
    &["regards"],
    &["sincerely"],
    &["signed"],
    &["gruß"],
    &["gruße"],
    &["grußen"],
    &["grusse"],
    &["grussen"],
    &["saludos"],
    &["atentamente"],
    &["cumprimentos"],
    &["cordialement"],
    &["saluti"],
    &["mr"],
    &["mrs"],
    &["ms"],
    &["dr"],
    &["herr"],
    &["herrn"],
    &["frau"],
    &["senhor"],
    &["senhora"],
    &["senor"],
    &["senora"],
    &["sr"],
    &["sra"],
    &["mme"],
    &["monsieur"],
    &["madame"],
    &["signor"],
    &["signora"],
];

/// A number, an address or another way to reach somebody follows.
const CONTACT_FOLLOWS: &[&str] = &[
    "telegram",
    "whatsapp",
    "discord",
    "instagram",
    "insta",
    "skype",
    "facebook",
    "snapchat",
    "tiktok",
    "tel",
    "phone",
    "telephone",
    "telefon",
    "telefonnummer",
    "handynummer",
    "telefono",
    "telefone",
    "telemovel",
    "movil",
    "cellulare",
    "email",
    "iban",
    "bic",
    "kontonummer",
    "address",
    "adresse",
    "anschrift",
    "direccion",
    "morada",
    "indirizzo",
];

const STREETS: &[&str] = &[
    "street",
    "st",
    "road",
    "rd",
    "avenue",
    "ave",
    "lane",
    "drive",
    "square",
    "boulevard",
    "blvd",
    "strasse",
    "straße",
    "str",
    "platz",
    "allee",
    "gasse",
    "rua",
    "avenida",
    "av",
    "travessa",
    "praca",
    "largo",
    "estrada",
    "calle",
    "plaza",
    "paseo",
    "carretera",
    "rue",
    "place",
    "chemin",
    "impasse",
    "quai",
    "via",
    "viale",
    "piazza",
    "corso",
    "vicolo",
    "strada",
];

/// German writes the name of a street and this as one word.
const STREET_ENDINGS: &[&str] = &["strasse", "straße", "str", "platz", "allee", "gasse", "weg"];

const NUMBER_WORDS: &[&str] = &[
    "zero", "oh", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "double",
    "triple", "null", "eins", "zwei", "zwo", "drei", "vier", "funf", "sechs", "sieben", "acht",
    "neun", "um", "dois", "tres", "quatro", "cinco", "seis", "meia", "sete", "oito", "nove",
    "cero", "uno", "dos", "cuatro", "siete", "ocho", "nueve", "un", "deux", "trois", "quatre",
    "cinq", "sept", "huit", "neuf", "due", "tre", "quattro", "cinque", "sei", "sette", "otto",
];

const AT_WORDS: &[&str] = &["at", "arroba", "arobase", "chiocciola", "klammeraffe"];
const DOT_WORDS: &[&str] = &["dot", "punkt", "ponto", "punto", "point"];

/// Words that show that a text is German, where every noun is capitalized.
const GERMAN: &[&str] = &[
    "ich", "nicht", "und", "der", "das", "ist", "habe", "ein", "mein",
];

/// Letters and digits in lower case, without accents.
fn key_of(word: &str) -> String {
    word.nfkd()
        .filter(|letter| letter.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Letters that look different and mean the same become plain ones, and those
/// that nobody sees are left out.
fn plain(text: &str) -> String {
    text.nfkc()
        .filter(|letter| {
            !matches!(letter, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}' | '\u{feff}')
        })
        .collect()
}

fn ends_sentence(word: &str) -> bool {
    word.trim_end_matches(['"', '\'', ')', '”', '»'])
        .ends_with(['.', '!', '?', ',', ';', ':'])
}

/// Like `ends_sentence`, but a comma or a colon does not end anything.
fn is_last_word(word: &str) -> bool {
    word.trim_end_matches(['"', '\'', ')', '”', '»'])
        .ends_with(['.', '!', '?'])
}

fn is_capitalized(word: &str) -> bool {
    let mut letters = word.chars().filter(|letter| letter.is_alphabetic());
    // "I", "I'm" and "I've" are no names.
    letters.next().is_some_and(char::is_uppercase)
        && word.trim_matches(|letter: char| !letter.is_alphanumeric()) != "I"
        && !word.starts_with("I'")
        && !word.starts_with("I’")
}

fn has_number(word: &str) -> bool {
    word.chars().any(char::is_numeric)
}

/// Addresses of mails and sites, also when a dot and a letter follow each other
/// without a space.
fn is_address(word: &str) -> bool {
    let lower = word.to_lowercase();
    let letters: Vec<char> = lower.chars().collect();
    lower.contains('@')
        || lower.contains("://")
        || ["(at)", "[at]", "{at}", "<at>", "(dot)", "[dot]", "(punkt)"]
            .iter()
            .any(|sign| lower.contains(sign) && lower != *sign)
        || letters
            .windows(3)
            .any(|part| part[0].is_alphanumeric() && part[1] == '.' && part[2].is_alphanumeric())
}

struct Words<'a> {
    words: Vec<&'a str>,
    keys: Vec<String>,
    gone: Vec<bool>,
}

impl Words<'_> {
    fn remove(&mut self, from: usize, to: usize) {
        let last = to.min(self.words.len());
        if from < last {
            self.gone[from..last].fill(true);
        }
    }

    /// Up to `most` words from `from` on, no further than the end of the sentence.
    fn remove_following(&mut self, from: usize, most: usize) {
        for index in from..(from + most).min(self.words.len()) {
            self.gone[index] = true;
            if ends_sentence(self.words[index]) {
                break;
            }
        }
    }

    fn is(&self, index: usize, list: &[&str]) -> bool {
        self.keys
            .get(index)
            .is_some_and(|key| list.contains(&key.as_str()))
    }

    fn capitalized(&self, index: usize) -> bool {
        self.words
            .get(index)
            .is_some_and(|word| is_capitalized(word))
    }

    /// Runs of words that `matches`, if there are at least `least` in a row.
    fn remove_runs(&mut self, least: usize, matches: impl Fn(&Self, usize) -> bool) {
        let mut start = 0;
        while start < self.words.len() {
            let mut end = start;
            while end < self.words.len() && matches(self, end) {
                end += 1;
            }
            if end - start >= least {
                self.remove(start, end);
            }
            start = end + 1;
        }
    }

    fn known_names(&mut self, names: &[String]) {
        let mut whole = Vec::new();
        let mut parts = Vec::new();
        for name in names {
            let key = key_of(name);
            if !key.is_empty() {
                whole.push(key);
            }
            // The first half of a mail address is often the name of a person.
            if let Some((person, _)) = name.split_once('@') {
                whole.push(key_of(person));
                parts.extend(
                    person
                        .split(|letter: char| !letter.is_alphabetic())
                        .map(key_of)
                        .filter(|part| part.chars().count() >= 3),
                );
            }
        }
        whole.retain(|name| !name.is_empty());
        for index in 0..self.words.len() {
            let key = &self.keys[index];
            if whole.iter().any(|name| key.contains(name.as_str())) || parts.contains(key) {
                self.gone[index] = true;
            }
        }
        // A name of several words, or one that was pulled apart.
        for name in whole.iter().filter(|name| name.chars().count() >= 3) {
            for start in 0..self.words.len() {
                let mut rest = name.as_str();
                for end in start..self.words.len() {
                    let Some(left) = rest.strip_prefix(self.keys[end].as_str()) else {
                        break;
                    };
                    rest = left;
                    if rest.is_empty() {
                        self.remove(start, end + 1);
                        break;
                    }
                }
            }
        }
    }

    fn mail_addresses(&mut self) {
        for index in 0..self.words.len() {
            let word = self.words[index];
            let bare = word.trim_matches([',', ';', '.', '!', '?']);
            if bare.starts_with('@') || bare.ends_with('@') {
                self.remove(index.saturating_sub(1), index + 2);
                let mut next = index + 2;
                while self
                    .words
                    .get(next)
                    .is_some_and(|word| word.starts_with('.'))
                {
                    self.remove(next, next + 2);
                    next += 2;
                }
            }
            if !self.is(index, AT_WORDS) {
                continue;
            }
            // "at" is an ordinary word, "(at)" is not.
            let dot = (index + 1..index + 6)
                .find(|next| self.is(*next, DOT_WORDS) || self.words.get(*next) == Some(&"."));
            if let Some(dot) = dot {
                self.remove(index.saturating_sub(4), dot + 2);
            } else if self.keys[index] != "at" || word.starts_with(['(', '[', '{', '<', '*']) {
                self.remove(index.saturating_sub(2), index + 4);
            }
        }
    }

    /// What stands around a number: the name of a street and that of a town.
    fn places(&mut self) {
        for index in 0..self.words.len() {
            let is_street = self.is(index, STREETS);
            let ends_so = STREET_ENDINGS.iter().any(|ending| {
                let key = &self.keys[index];
                key.len() > ending.len() + 2 && key.ends_with(ending)
            });
            if ends_so {
                self.gone[index] = true;
            }
            if is_street || ends_so {
                let near = index.saturating_sub(5)..(index + 7).min(self.words.len());
                for number in near.filter(|near| has_number(self.words[*near])) {
                    let (first, last) = (index.min(number), index.max(number));
                    self.gone[first..=last].fill(true);
                }
                let capitals = (index.saturating_sub(3)..index + 4)
                    .filter(|near| *near != index && self.capitalized(*near))
                    .collect::<Vec<_>>();
                for near in capitals {
                    self.gone[index] = true;
                    self.gone[near] = true;
                }
            }
            if !has_number(self.words[index]) {
                continue;
            }
            for near in (index.saturating_sub(3)..index).rev() {
                if !self.capitalized(near) {
                    break;
                }
                self.gone[near] = true;
            }
            for near in index + 1..index + 4 {
                if !self.capitalized(near) {
                    break;
                }
                self.gone[near] = true;
            }
            // A town after its postal code.
            let digits = self.words[index].chars().filter(|c| c.is_numeric()).count();
            if (4..=8).contains(&digits) && !ends_sentence(self.words[index]) {
                self.remove(index + 1, index + 2);
            }
        }
    }

    fn introductions(&mut self) {
        for index in 0..self.words.len() {
            for phrase in NAME_FOLLOWS {
                let matches = phrase.iter().enumerate().all(|(offset, part)| {
                    self.keys.get(index + offset).map(String::as_str) == Some(*part)
                });
                if matches {
                    self.remove_following(index + phrase.len(), 3);
                }
            }
            if self.is(index, CONTACT_FOLLOWS) {
                self.remove_following(index + 1, 3);
            }
        }
    }

    /// Names begin with a capital letter. So does every noun in German, where
    /// only two in a row count.
    fn capitals(&mut self) {
        let mut hints: Vec<&str> = GERMAN
            .iter()
            .copied()
            .filter(|word| self.keys.iter().any(|key| key == word))
            .collect();
        hints.dedup();
        self.remove_runs(2, Self::capitalized);
        if hints.len() >= 2 {
            return;
        }
        for index in 1..self.words.len() {
            if self.capitalized(index) && !is_last_word(self.words[index - 1]) {
                self.gone[index] = true;
            }
        }
    }
}

/// Takes names, addresses and every number out of what a player wrote. It looks
/// at how the words stand together, because numbers and addresses are written in
/// many ways, and removes too much rather than too little. It still cannot
/// recognize everything that names a person, so the text is sent only if a staff
/// member asks for it, and the page says so.
pub fn scrub(text: &str, names: &[String], longest: usize) -> String {
    let text = plain(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut found = Words {
        keys: words.iter().map(|word| key_of(word)).collect(),
        gone: words
            .iter()
            .map(|word| has_number(word) || is_address(word))
            .collect(),
        words,
    };
    found.known_names(names);
    found.mail_addresses();
    found.places();
    found.introductions();
    found.capitals();
    found.remove_runs(3, |all, index| all.is(index, NUMBER_WORDS));
    // Letters with spaces between them.
    found.remove_runs(4, |all, index| all.keys[index].chars().count() == 1);
    found
        .words
        .iter()
        .zip(&found.gone)
        .map(|(word, gone)| if *gone { REMOVED } else { word })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|letter| !letter.is_control())
        .take(longest)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_numbers_and_answers_leave() {
        let evidence = json!({"trades": 3, "regular": true, "name": "Ada", "otherId": 7,
                              "list": [1]});
        assert_eq!(
            plain_evidence(&evidence),
            json!({"trades": 3, "regular": true})
        );
        assert_eq!(pseudonym(0), "player_A");
        assert_eq!(pseudonym(27), "player_B1");
    }

    #[test]
    fn what_names_a_person_is_removed() {
        let text =
            "I am Ada, ada@example.test, 10.0.0.12, +351912345678, see https://x.test\nplease";
        assert_eq!(
            scrub(text, &["ADA".into()], 500),
            "I am [removed] [removed] [removed] [removed] see [removed] please"
        );
        assert_eq!(scrub("abcdef", &[], 3), "abc");
    }

    /// Each text, and what must not be left of it.
    fn nothing_left(cases: &[(&str, &[&str])]) {
        let known = ["Nova Prime".to_string(), "lena.brandt@example.test".into()];
        for (text, secrets) in cases {
            let sent = scrub(text, &known, 2_000).to_lowercase();
            let packed: String = sent.chars().filter(|c| c.is_alphanumeric()).collect();
            assert!(!sent.chars().any(char::is_numeric), "{text}: {sent}");
            for secret in *secrets {
                assert!(!sent.contains(secret), "{text}: {sent}");
                assert!(!packed.contains(secret), "{text}: {sent}");
            }
        }
    }

    #[test]
    fn numbers_are_removed_however_they_are_written() {
        nothing_left(&[
            ("call 0171 555 0142 please", &[]),
            ("call 020 7946 0958", &[]),
            ("(+351) 91-234 56 78 or 0 1 7 1 5 5 5", &[]),
            ("０１７１ ５５５ ٠١٤٢ ①②③", &[]),
            ("0171\u{200b}555\u{a0}0142", &[]),
            ("card 4111 1111 1111 1111 until 12/29", &[]),
            ("DE89 3704 0044 0532 0130 00", &["de"]),
            (
                "it is zero one seven one, five five five",
                &["zero", "seven", "five"],
            ),
            ("null eins sieben eins fünf", &["null", "sieben", "fünf"]),
            ("nove um dois três quatro", &["nove", "dois", "quatro"]),
        ]);
    }

    #[test]
    fn addresses_are_removed_however_they_are_written() {
        nothing_left(&[
            ("write to mia (at) example . test", &["mia", "example"]),
            ("mia at example dot test please", &["mia", "example"]),
            ("mia @ example.test", &["mia", "example"]),
            ("mia@ example.test", &["mia", "example"]),
            ("mia[at]example[dot]test", &["mia", "example"]),
            ("mia＠example．test", &["mia", "example"]),
            ("mia arroba example ponto pt", &["mia", "example"]),
            ("come to shop.example now", &["shop"]),
            (
                "i live in hauptstraße 5, 10115 berlin",
                &["haupt", "berlin"],
            ),
            ("rua das flores 12, 1200-195 lisboa", &["flores", "lisboa"]),
            (
                "12 Rosewood Road, Springfield",
                &["rosewood", "springfield"],
            ),
            ("vive en calle del sol 8, 28013 madrid", &["sol", "madrid"]),
            ("via Roma 5, 00184 roma", &["roma"]),
            ("my discord is starfox now", &["starfox"]),
        ]);
    }

    #[test]
    fn names_are_removed_however_they_are_written() {
        nothing_left(&[
            ("nova prime did it, NOVA-PRIME too", &["nova", "prime"]),
            ("n o v a p r i m e did it", &["nova"]),
            ("Lena and brandt did it", &["lena", "brandt"]),
            ("Nová Príme did it", &["nov"]),
            ("my name is john smith.", &["john", "smith"]),
            ("ich heiße karla neumann", &["karla", "neumann"]),
            ("je m’appelle paul martin", &["paul", "martin"]),
            ("chamo-me rui costa", &["rui", "costa"]),
            ("Mi chiamo Luca", &["luca"]),
            ("it was my brother Kevin", &["kevin"]),
            (
                "Ich habe nicht betrogen, das war Kevin Schulze",
                &["kevin", "schulze"],
            ),
            ("best regards tom", &["tom"]),
        ]);
    }

    #[test]
    fn what_the_player_wants_to_say_is_left() {
        for text in [
            "I never used a program. My phone was off that night, and I played by hand.",
            "Ich habe kein Programm benutzt und nicht betrogen. Bitte prüft das noch einmal.",
            "Eu nunca usei um programa e joguei sempre sem ajuda.",
        ] {
            let sent = scrub(text, &["Ada".into()], 500);
            let left = sent.split(' ').filter(|word| *word != REMOVED).count();
            assert!(
                left * 4 >= text.split(' ').count() * 3,
                "too much is gone: {sent}"
            );
        }
    }

    #[test]
    fn a_long_text_of_one_kind_is_no_problem() {
        let text = "a ".repeat(50_000);
        assert!(scrub(&text, &["aaaa".into()], 100).chars().count() <= 100);
    }
}
