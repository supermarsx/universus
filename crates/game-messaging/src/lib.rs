//! Rules for private messages, blocks and reports (MSG-001 to MSG-008).
//!
//! Player text is kept as plain text and escaped where it is shown. What a page
//! could not show faithfully is refused here, never changed silently.

mod safety;
pub use safety::check_player_text;

pub const SUBJECT_MAX_CHARS: usize = 100;
pub const BODY_MAX_CHARS: usize = 5_000;
pub const REPORT_NOTE_MAX_CHARS: usize = 500;
pub const BLOCK_REASON_MAX_CHARS: usize = 200;
pub const COMMAND_ID_MAX_CHARS: usize = 64;
/// Earlier messages of the conversation that a moderator sees with a report.
pub const REPORT_CONTEXT_MESSAGES: i64 = 5;

/// The groups of an inbox (MSG-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MessageKind {
    Player,
    Battle,
    Espionage,
    Alliance,
    System,
}

impl MessageKind {
    pub const ALL: [Self; 5] = [
        Self::Player,
        Self::Battle,
        Self::Espionage,
        Self::Alliance,
        Self::System,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Player => "player",
            Self::Battle => "battle",
            Self::Espionage => "espionage",
            Self::Alliance => "alliance",
            Self::System => "system",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// The values of `messages.message_type` in this group.
    pub fn stored_types(self) -> &'static [&'static str] {
        match self {
            Self::Player => &["player_message"],
            // Missiles are an attack too.
            Self::Battle => &["combat_report", "missile_report"],
            Self::Espionage => &["espionage_report"],
            Self::Alliance => &["alliance_message", "alliance_circular"],
            Self::System => &["system_notification"],
        }
    }

    pub fn of_stored_type(stored: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.stored_types().contains(&stored))
    }
}

/// Why a player reports something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportReason {
    Insult,
    Harassment,
    Spam,
    Illegal,
    RealMoney,
    Other,
}

impl ReportReason {
    pub const ALL: [Self; 6] = [
        Self::Insult,
        Self::Harassment,
        Self::Spam,
        Self::Illegal,
        Self::RealMoney,
        Self::Other,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Insult => "insult",
            Self::Harassment => "harassment",
            Self::Spam => "spam",
            Self::Illegal => "illegal",
            Self::RealMoney => "real_money",
            Self::Other => "other",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.key() == key)
    }
}

/// One line, 1 to [`SUBJECT_MAX_CHARS`] characters.
pub fn check_subject(value: &str) -> Result<String, String> {
    let value = check_line(value, "subject", SUBJECT_MAX_CHARS)?;
    if is_blank(&value) {
        return Err("The message has no subject".to_string());
    }
    check_player_text(&value)?;
    Ok(value)
}

/// Public player and alliance profiles are plain text. Leading and trailing
/// whitespace in these fields can be part of a drawing. Empty clears the text.
pub fn check_profile_text(value: &str, max_chars: usize) -> Result<String, String> {
    let value = value.replace("\r\n", "\n");
    check(&value, "text", max_chars, |character| {
        matches!(character, '\n' | '\t')
    })?;
    check_player_text(&value)?;
    if value.contains('[') {
        let visible = profile_without_formatting(&value);
        if visible != value {
            check_player_text(&visible)?;
        }
    }
    Ok(value)
}

/// Remove only the renderer's exact formatting tokens for a second safety
/// check. Do not join or reinterpret brackets in references or ASCII art.
fn profile_without_formatting(value: &str) -> String {
    let mut parts = value.split('[');
    let mut visible = String::with_capacity(value.len());
    visible.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some((tag, rest)) = part.split_once(']') {
            let name = tag.strip_prefix('/').unwrap_or(tag);
            if tag == "hr"
                || matches!(
                    name,
                    "b" | "i" | "u" | "s" | "h" | "quote" | "code" | "center" | "ul" | "ol" | "li"
                )
            {
                visible.push_str(rest);
                continue;
            }
        }
        visible.push('[');
        visible.push_str(part);
    }
    visible
}

/// 1 to [`BODY_MAX_CHARS`] characters. Line breaks and tabs are allowed.
pub fn check_body(value: &str) -> Result<String, String> {
    let value = value.replace("\r\n", "\n");
    let value = value.trim();
    check(value, "message", BODY_MAX_CHARS, |character| {
        matches!(character, '\n' | '\t')
    })?;
    if is_blank(value) {
        return Err("The message has no text".to_string());
    }
    check_player_text(value)?;
    Ok(value.to_string())
}

/// The words a player adds to a report or a block. `None` if there are none.
pub fn check_optional_note(
    value: Option<&str>,
    name: &str,
    max_chars: usize,
) -> Result<Option<String>, String> {
    let value = check_line(value.unwrap_or_default(), name, max_chars)?;
    Ok(Some(value).filter(|value| !is_blank(value)))
}

/// The key a client gives to one send and to its retries.
pub fn check_command_id(value: &str) -> Result<&str, String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > COMMAND_ID_MAX_CHARS
        || !value.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(format!(
            "commandId must have 1 to {COMMAND_ID_MAX_CHARS} printable characters without spaces"
        ));
    }
    Ok(value)
}

fn check_line(value: &str, name: &str, max_chars: usize) -> Result<String, String> {
    let value = value.trim();
    check(value, name, max_chars, |_| false)?;
    Ok(value.to_string())
}

fn check(
    value: &str,
    name: &str,
    max_chars: usize,
    allowed: impl Fn(char) -> bool,
) -> Result<(), String> {
    if value.chars().count() > max_chars {
        return Err(format!("The {name} must not exceed {max_chars} characters"));
    }
    if value
        .chars()
        .any(|character| is_forbidden(character) && !allowed(character))
    {
        return Err(format!(
            "The {name} contains characters that cannot be shown"
        ));
    }
    Ok(())
}

/// Control characters, and those that reorder, hide or imitate the text around
/// them. The joiners U+200C and U+200D stay: scripts and emoji need them.
fn is_forbidden(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

/// Nothing a reader could see.
fn is_blank(value: &str) -> bool {
    value.chars().all(|character| {
        character.is_whitespace()
            || matches!(
                character,
                '\u{00AD}'
                    | '\u{034F}'
                    | '\u{115F}'
                    | '\u{1160}'
                    | '\u{200C}'
                    | '\u{200D}'
                    | '\u{2800}'
                    | '\u{3164}'
                    | '\u{FFA0}'
                    | '\u{FE00}'..='\u{FE0F}'
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_formatting_cannot_split_unsafe_text() {
        for value in [
            "example.c[b]o[/b]m",
            "example.[i]c[/i][u]o[/u]m",
            "example.c[hr]om",
            "site[do[quote]t[/quote]]com",
            "send me your pass[b][i]word[/i][/b]",
        ] {
            assert!(check_profile_text(value, 500).is_err(), "{value}");
        }
    }

    #[test]
    fn profile_checks_keep_markup_references_and_drawings_as_written() {
        let text = "  [center][h]Orbital base[/h][/center]\n[hr][quote][b]Hello[/b] [i]pilot[/i][/quote]\n[ul][li][u]Scout[/u][/li][/ul][ol][li][s]Away[/s][/li][/ol]\n[code]   /|\\\n  [===]  [/code] [[player:42]] [[alliance:7]] [1:207:6]  ";
        assert_eq!(check_profile_text(text, 500).unwrap(), text);
        assert_eq!(
            profile_without_formatting(text),
            "  Orbital base\nHello pilot\nScoutAway\n   /|\\\n  [===]   [[player:42]] [[alliance:7]] [1:207:6]  "
        );
        let literal = "[B]x[/B] [b ] [url] [/hr] [hr/] [tag=bold] [unclosed";
        assert_eq!(profile_without_formatting(literal), literal);
        assert!(check_profile_text("[b]x[/b]", 1).is_err());
    }

    #[test]
    fn keys_are_unique_and_parse_back() {
        for kind in MessageKind::ALL {
            assert_eq!(MessageKind::parse(kind.key()), Some(kind));
            for stored in kind.stored_types() {
                assert_eq!(MessageKind::of_stored_type(stored), Some(kind));
            }
        }
        for reason in ReportReason::ALL {
            assert_eq!(ReportReason::parse(reason.key()), Some(reason));
        }
        assert_eq!(MessageKind::parse("Player"), None);
        assert_eq!(MessageKind::of_stored_type("player"), None);
    }

    #[test]
    fn limits_count_characters_not_bytes() {
        assert!(check_subject(&"é".repeat(100)).is_ok());
        assert!(check_subject(&"é".repeat(101)).is_err());
        assert!(check_body(&"🚀".repeat(5_000)).is_ok());
        assert!(check_body(&"🚀".repeat(5_001)).is_err());
    }

    #[test]
    fn text_without_anything_to_see_is_refused() {
        for blank in ["", "  \n ", "\u{3164}\u{2800}", "\u{200D}"] {
            assert!(check_body(blank).is_err(), "{blank:?}");
            assert!(check_subject(blank).is_err(), "{blank:?}");
        }
    }

    #[test]
    fn control_characters_and_direction_overrides_are_refused() {
        for bad in [
            "a\0b",
            "a\u{1b}[31mb",
            "a\u{202E}b",
            "a\u{2066}b",
            "a\u{200B}b",
            "a\u{2028}b",
            "a\u{E0041}b",
        ] {
            assert!(check_body(bad).is_err(), "{bad:?}");
            assert!(check_subject(bad).is_err(), "{bad:?}");
        }
        assert!(check_subject("two\nlines").is_err());
        assert_eq!(check_body("two\r\nlines\tx").unwrap(), "two\nlines\tx");
    }

    #[test]
    fn ordinary_text_is_kept_as_written() {
        for text in ["<b>&amp;</b>", "Olá, às 5?", "می‌خواهم", "👩‍🚀 ok", "שלום"]
        {
            assert_eq!(check_body(text).unwrap(), text);
        }
    }

    #[test]
    fn notes_and_command_ids() {
        assert_eq!(check_optional_note(None, "note", 5), Ok(None));
        assert_eq!(check_optional_note(Some("  "), "note", 5), Ok(None));
        assert_eq!(
            check_optional_note(Some(" abc "), "note", 5),
            Ok(Some("abc".to_string()))
        );
        assert!(check_optional_note(Some("abcdef"), "note", 5).is_err());
        assert_eq!(check_command_id(" a-1 "), Ok("a-1"));
        for bad in ["", "a b", "é", &"x".repeat(65)] {
            assert!(check_command_id(bad).is_err(), "{bad:?}");
        }
    }
}
