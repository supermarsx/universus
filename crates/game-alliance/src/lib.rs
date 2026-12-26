//! Rules of alliances: ranks, rights, texts and logos (ALL-001 to ALL-014).
//!
//! Nothing here stores anything. `platform_db` applies these rules inside the
//! transaction that makes the change.
#![forbid(unsafe_code)]

mod logo;

pub use logo::{check_logo, LogoError, LogoFormat, LOGO_MAX_BYTES, LOGO_MAX_SIDE, LOGO_PRESETS};

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

pub const NAME_MIN_CHARS: usize = 3;
pub const NAME_MAX_CHARS: usize = 50;
pub const TAG_MIN_CHARS: usize = 2;
pub const TAG_MAX_CHARS: usize = 8;
pub const DESCRIPTION_MAX_CHARS: usize = 5_000;
pub const APPLICATION_MAX_CHARS: usize = 1_000;
pub const DECLARATION_MAX_CHARS: usize = 500;
pub const CIRCULAR_SUBJECT_MAX_CHARS: usize = 100;
pub const CIRCULAR_TEXT_MAX_CHARS: usize = 5_000;
pub const WAR_DAYS: i32 = 30;

/// From the lowest to the highest, so that `a > b` means "a outranks b".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllianceRank {
    Recruit,
    Member,
    Officer,
    Leader,
    Founder,
}

impl AllianceRank {
    pub const ALL: [Self; 5] = [
        Self::Founder,
        Self::Leader,
        Self::Officer,
        Self::Member,
        Self::Recruit,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Founder => "founder",
            Self::Leader => "leader",
            Self::Officer => "officer",
            Self::Member => "member",
            Self::Recruit => "recruit",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|rank| rank.key() == value)
    }

    /// The founder and leaders hold every right; the rest is set per alliance.
    pub fn has_every_right(self) -> bool {
        self >= Self::Leader
    }

    /// Rights of the rank in a new alliance.
    pub fn default_rights(self) -> BTreeSet<AllianceRight> {
        match self {
            Self::Founder | Self::Leader => AllianceRight::ALL.into_iter().collect(),
            Self::Officer => [
                AllianceRight::ManageMembers,
                AllianceRight::SendAnnouncements,
                AllianceRight::ViewTreasury,
                AllianceRight::ManageTerritory,
            ]
            .into(),
            Self::Member | Self::Recruit => BTreeSet::new(),
        }
    }
}

impl fmt::Display for AllianceRank {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.key())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllianceRight {
    /// Applications and invitations.
    ManageMembers,
    ManageRanks,
    DeclareWar,
    ManageDiplomacy,
    /// Kept from the schema; no action asks for it yet.
    ManageResources,
    SendAnnouncements,
    ViewTreasury,
    WithdrawResources,
    /// Kept from the schema; no action asks for it yet.
    ManageTerritory,
    KickMembers,
}

impl AllianceRight {
    pub const ALL: [Self; 10] = [
        Self::ManageMembers,
        Self::ManageRanks,
        Self::DeclareWar,
        Self::ManageDiplomacy,
        Self::ManageResources,
        Self::SendAnnouncements,
        Self::ViewTreasury,
        Self::WithdrawResources,
        Self::ManageTerritory,
        Self::KickMembers,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::ManageMembers => "manage_members",
            Self::ManageRanks => "manage_ranks",
            Self::DeclareWar => "declare_war",
            Self::ManageDiplomacy => "manage_diplomacy",
            Self::ManageResources => "manage_resources",
            Self::SendAnnouncements => "send_announcements",
            Self::ViewTreasury => "view_treasury",
            Self::WithdrawResources => "withdraw_resources",
            Self::ManageTerritory => "manage_territory",
            Self::KickMembers => "kick_members",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|right| right.key() == value)
    }
}

/// Whether someone of `actor` rank may move a member from `current` to `new`.
/// Nobody acts on an equal or higher rank, gives away their own, or hands out a
/// rank with rights they lack. The founder's rank moves only by transfer.
pub fn may_change_rank(
    actor: AllianceRank,
    actor_rights: &BTreeSet<AllianceRight>,
    current: AllianceRank,
    new: AllianceRank,
    new_rights: &BTreeSet<AllianceRight>,
) -> bool {
    actor_rights.contains(&AllianceRight::ManageRanks)
        && current < actor
        && new < actor
        && new_rights.is_subset(actor_rights)
}

/// Checks a name and returns it as it is stored.
pub fn check_name(value: &str) -> Result<String, &'static str> {
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = value.chars().count();
    if !(NAME_MIN_CHARS..=NAME_MAX_CHARS).contains(&length) {
        return Err("The alliance name must have 3 to 50 characters");
    }
    if value.chars().any(is_forbidden) {
        return Err("The alliance name contains characters that cannot be shown");
    }
    game_messaging::check_player_text(&value)
        .map_err(|_| "Links and requests for credentials are not allowed")?;
    Ok(value)
}

pub fn check_tag(value: &str) -> Result<String, &'static str> {
    let value = value.trim();
    if !(TAG_MIN_CHARS..=TAG_MAX_CHARS).contains(&value.len())
        || !value.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err("The alliance tag must have 2 to 8 letters or digits");
    }
    Ok(value.to_string())
}

/// Checks text of several lines. It is stored as written; whoever shows it
/// escapes it.
pub fn check_text(value: &str, max_chars: usize) -> Result<String, String> {
    let value = value.replace("\r\n", "\n");
    let value = value.trim();
    if value.chars().count() > max_chars {
        return Err(format!("The text must not exceed {max_chars} characters"));
    }
    if value
        .chars()
        .any(|character| !matches!(character, '\n' | '\t') && is_forbidden(character))
    {
        return Err("The text contains characters that cannot be shown".to_string());
    }
    game_messaging::check_player_text(value)?;
    Ok(value.to_string())
}

/// Control characters, and those that reorder or hide the text around them.
fn is_forbidden(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}' | '\u{FEFF}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rights(list: &[AllianceRight]) -> BTreeSet<AllianceRight> {
        list.iter().copied().collect()
    }

    #[test]
    fn ranks_are_ordered_and_named_as_in_the_schema() {
        for pair in AllianceRank::ALL.windows(2) {
            assert!(pair[0] > pair[1]);
        }
        for rank in AllianceRank::ALL {
            assert_eq!(AllianceRank::parse(rank.key()), Some(rank));
        }
        for right in AllianceRight::ALL {
            assert_eq!(AllianceRight::parse(right.key()), Some(right));
        }
        assert_eq!(AllianceRank::parse("Founder"), None);
    }

    #[test]
    fn all_006_nobody_moves_an_equal_or_hands_out_more_than_they_have() {
        use AllianceRank::*;
        let all = Leader.default_rights();
        let none = BTreeSet::new();
        assert!(may_change_rank(Founder, &all, Recruit, Leader, &all));
        assert!(!may_change_rank(Founder, &all, Leader, Founder, &all));
        assert!(may_change_rank(Leader, &all, Officer, Member, &none));
        assert!(!may_change_rank(Leader, &all, Leader, Member, &none));
        assert!(!may_change_rank(Leader, &all, Member, Leader, &all));

        let officer = rights(&[AllianceRight::ManageRanks]);
        assert!(may_change_rank(Officer, &officer, Recruit, Member, &none));
        let member = rights(&[AllianceRight::WithdrawResources]);
        assert!(!may_change_rank(
            Officer, &officer, Recruit, Member, &member
        ));
        assert!(!may_change_rank(Officer, &none, Recruit, Member, &none));
    }

    #[test]
    fn names_and_tags() {
        assert_eq!(check_name("  Ordem   do  Sol "), Ok("Ordem do Sol".into()));
        assert_eq!(check_name("Ação"), Ok("Ação".into()));
        assert_eq!(check_name("<b>x</b>"), Ok("<b>x</b>".into()));
        assert!(check_name("ab").is_err());
        assert!(check_name(&"é".repeat(50)).is_ok());
        assert!(check_name(&"é".repeat(51)).is_err());
        assert!(check_name("evil\u{202E}name").is_err());
        assert!(check_name("nul\0name").is_err());

        assert_eq!(check_tag(" AbC1 "), Ok("AbC1".into()));
        for bad in ["A", "ABCDEFGHI", "A B", "A-B", "ÁB", ""] {
            assert!(check_tag(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn texts_keep_lines_and_refuse_control_characters() {
        assert_eq!(check_text(" a\r\nb ", 5), Ok("a\nb".into()));
        assert!(check_text("abcdef", 5).is_err());
        assert!(check_text("a\u{1b}[2J", 50).is_err());
        assert!(check_text("a\0", 50).is_err());
    }
}
