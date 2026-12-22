//! What may leave the game when a language model is asked (ANT-015).

use serde_json::{Map, Value};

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

/// Takes names, addresses and long numbers out of what a player wrote. It
/// cannot recognize everything that names a person, so the text is sent only if
/// a staff member asks for it.
pub fn scrub(text: &str, names: &[String], longest: usize) -> String {
    let names: Vec<String> = names
        .iter()
        .map(|name| name.to_lowercase())
        .filter(|name| !name.is_empty())
        .collect();
    text.split_whitespace()
        .map(|word| {
            let lower = word.to_lowercase();
            let digits = word.chars().filter(char::is_ascii_digit).count();
            let personal = word.contains('@')
                || lower.contains("://")
                || lower.contains("www.")
                || digits >= 5
                || (digits >= 3 && word.matches(['.', ':', '-', '/']).count() >= 2)
                || names.iter().any(|name| lower.contains(name.as_str()));
            if personal {
                "[removed]"
            } else {
                word
            }
        })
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
}
