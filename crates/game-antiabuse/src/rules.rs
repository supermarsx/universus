//! What staff can configure, within which limits, and the defaults.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

macro_rules! names {
    ($(#[$doc:meta])* $type:ident {
        $($(#[$variant_doc:meta])* $variant:ident => $name:literal,)*
    }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $type { $($(#[$variant_doc])* $variant,)* }

        impl $type {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name,)* }
            }

            pub fn parse(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|known| known.as_str() == name)
            }
        }
    };
}

names! {
    RuleKey {
        SharedAccess => "shared_access",
        Pushing => "pushing",
        Automation => "automation",
        OneSidedTrade => "one_sided_trade",
        AllianceTreasury => "alliance_treasury",
        /// Battles that one side seems to lose on purpose.
        ArrangedBattles => "arranged_battles",
        /// Loot of joint attacks that always goes to a guest.
        JointAttacks => "joint_attacks",
        /// Gifts in small parts on several ways, or through other players.
        Detours => "detours",
        /// A program that hides behind random pauses and nights.
        HiddenAutomation => "hidden_automation",
        /// Notes that together are worth a look.
        RepeatedNotes => "repeated_notes",
        RepeatedViolations => "repeated_violations",
        RepeatedBans => "repeated_bans",
    }
}

names! {
    Mode {
        Off => "off",
        /// Says what it would do and does nothing (ANT-019).
        Observe => "observe",
        Active => "active",
    }
}

names! {
    /// In order of weight.
    RuleAction {
        Note => "note",
        /// Opens a case for a person to look at.
        Flag => "flag",
        TemporaryBan => "temporary_ban",
        PermanentBan => "permanent_ban",
    }
}

impl RuleAction {
    pub const fn bans(self) -> bool {
        matches!(self, Self::TemporaryBan | Self::PermanentBan)
    }
}

/// One number of a rule, with its limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamSpec {
    pub name: &'static str,
    pub default: i64,
    pub min: i64,
    pub max: i64,
}

const fn param(name: &'static str, default: i64, min: i64, max: i64) -> ParamSpec {
    ParamSpec {
        name,
        default,
        min,
        max,
    }
}

const SHARED_ACCESS: &[ParamSpec] = &[
    param("min_shared_days", 2, 1, 60),
    // A network with more accounts than this says nothing about any two of them.
    param("crowd_size", 6, 2, 1_000),
];
const PUSHING: &[ParamSpec] = &[
    param("share_percent", 50, 1, 10_000),
    param("min_points", 1_000, 0, 1_000_000_000),
    // What came back within this time is no gift.
    param("return_hours", 168, 1, 720),
    // Help for somebody weaker is at most this severe.
    param("weaker_receiver_severity", 1, 1, 5),
];
const AUTOMATION: &[ParamSpec] = &[
    param("min_actions", 60, 10, 10_000),
    // Shorter pauses are somebody clicking through a list.
    param("min_interval_seconds", 120, 10, 86_400),
    param("tolerance_seconds", 1, 0, 600),
    // Below this it is an attentive player with a countdown, and not even a note.
    param("regular_percent", 80, 10, 100),
    param("rest_minutes", 240, 30, 1_440),
    param("rest_days", 4, 1, 30),
];
const ONE_SIDED_TRADE: &[ParamSpec] = &[
    param("min_trades", 3, 1, 1_000),
    param("advantage_percent", 25, 1, 100),
    // The loss, compared with one day of production of the losing side.
    param("min_loss_percent", 25, 0, 10_000),
];
const ALLIANCE_TREASURY: &[ParamSpec] = &[
    param("share_percent", 50, 1, 10_000),
    param("min_points", 1_000, 0, 1_000_000_000),
    // How far back a deposit is still known as that of its member.
    param("deposit_hours", 336, 1, 720),
    param("weaker_receiver_severity", 1, 1, 5),
];
const ARRANGED_BATTLES: &[ParamSpec] = &[
    // Three of a few battles go the same way by accident, also between friends.
    param("min_battles", 4, 2, 100),
    // One battle that is worth less does not count, in percent of a day of production.
    param("min_battle_percent", 40, 1, 10_000),
    param("share_percent", 200, 1, 100_000),
    // From here on it is striking even between two who have nothing to do with each other.
    param("many_battles", 5, 2, 100),
];
const JOINT_ATTACKS: &[ParamSpec] = &[
    param("min_battles", 8, 2, 100),
    param("share_percent", 300, 1, 100_000),
];
const DETOURS: &[ParamSpec] = &[
    param("min_ways", 2, 2, 8),
    // Of a day of production of the one who gives.
    param("share_percent", 400, 1, 100_000),
    // Through another player.
    param("min_times", 4, 1, 100),
    param("chain_percent", 150, 1, 100_000),
    // Accounts that feed the same one, what they give at least, and what it gets.
    param("min_feeders", 3, 2, 100),
    param("feeder_percent", 200, 1, 100_000),
    param("fed_percent", 200, 1, 100_000),
    // A common project is over sooner.
    param("feeding_days", 9, 1, 180),
];
const HIDDEN_AUTOMATION: &[ParamSpec] = &[
    param("min_actions", 150, 50, 100_000),
    // Signs weigh one or two. Two sources are needed in any case.
    param("min_weight", 3, 2, 10),
];
// Of the same rule, about the same other player.
const REPEATED_NOTES: &[ParamSpec] = &[param("notes", 4, 2, 100)];
const REPEATED_VIOLATIONS: &[ParamSpec] = &[
    param("violations", 3, 2, 100),
    param("min_severity", 3, 2, 5),
];
const REPEATED_BANS: &[ParamSpec] = &[param("earlier_bans", 2, 1, 20)];

impl RuleKey {
    pub const fn params(self) -> &'static [ParamSpec] {
        match self {
            Self::SharedAccess => SHARED_ACCESS,
            Self::Pushing => PUSHING,
            Self::Automation => AUTOMATION,
            Self::OneSidedTrade => ONE_SIDED_TRADE,
            Self::AllianceTreasury => ALLIANCE_TREASURY,
            Self::ArrangedBattles => ARRANGED_BATTLES,
            Self::JointAttacks => JOINT_ATTACKS,
            Self::Detours => DETOURS,
            Self::HiddenAutomation => HIDDEN_AUTOMATION,
            Self::RepeatedNotes => REPEATED_NOTES,
            Self::RepeatedViolations => REPEATED_VIOLATIONS,
            Self::RepeatedBans => REPEATED_BANS,
        }
    }

    /// Looks at play. The others count what these found.
    pub const fn is_signal(self) -> bool {
        !matches!(
            self,
            Self::RepeatedNotes | Self::RepeatedViolations | Self::RepeatedBans
        )
    }

    /// Whether staff may let its findings count towards a ban before a person has
    /// looked at them. Never for an address (ANT-007), nor for what one player gives
    /// another, whichever way: a machine cannot see why.
    pub const fn can_be_strong(self) -> bool {
        matches!(self, Self::Automation)
    }

    /// About what one player gave another, whichever way, and about programs that
    /// only several signs together give away. Friends, alliances and people with
    /// habits do the same, so only a person can tell. No setting makes it ban
    /// before one has confirmed it (ANT-005).
    pub const fn needs_a_person(self) -> bool {
        matches!(
            self,
            Self::Pushing
                | Self::OneSidedTrade
                | Self::AllianceTreasury
                | Self::ArrangedBattles
                | Self::JointAttacks
                | Self::Detours
                | Self::HiddenAutomation
        )
    }

    /// What the banned player reads. No threshold and no other player in it
    /// (ANT-020).
    pub const fn ban_reason(self) -> &'static str {
        match self {
            Self::SharedAccess => "Automatic check: accounts used together",
            Self::Pushing => "Automatic check: one-sided transfers of resources to another account",
            Self::Automation => "Automatic check: play that looks automated",
            Self::OneSidedTrade => "Automatic check: one-sided trades with another account",
            Self::AllianceTreasury => "Automatic check: resources passed on by a treasury",
            Self::ArrangedBattles => {
                "Automatic check: battles lost for the gain of another account"
            }
            Self::JointAttacks => "Automatic check: one-sided loot of joint attacks",
            Self::Detours => "Automatic check: resources passed on to another account by detours",
            Self::HiddenAutomation => "Automatic check: play that looks automated",
            Self::RepeatedNotes => "Automatic check: play that was noticed repeatedly",
            Self::RepeatedViolations => "Automatic check: repeated breaches of the rules of play",
            Self::RepeatedBans => "Automatic check: further breaches after earlier bans",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub key: RuleKey,
    /// 0 is the default of the program.
    pub version: i32,
    pub mode: Mode,
    pub action: RuleAction,
    /// 1 to 5.
    pub severity: i32,
    pub window_hours: i32,
    /// For a temporary ban.
    pub ban_hours: Option<i32>,
    /// Its findings count towards a ban without a person who confirmed them.
    pub strong_evidence: bool,
    pub params: BTreeMap<String, i64>,
}

/// Findings and network addresses are kept for six months at most.
pub const MAX_WINDOW_HOURS: i32 = 180 * 24;
/// From here on a person has to look. What is less severe is a note.
pub const CASE_SEVERITY: i32 = 3;
const MAX_BAN_HOURS: i32 = 365 * 24;
/// Code and words of a refused setting that would ban without a person.
pub const NEEDS_CONFIRMATION: &str = "needs_confirmation";
pub const NEEDS_CONFIRMATION_REASON: &str =
    "This rule cannot ban by itself. Honest players also give, lend, trade and lose unevenly or \
     play by the clock, so a person has to confirm each finding first.";

impl Rule {
    pub fn default_for(key: RuleKey) -> Self {
        let (mode, action, severity, window_hours, ban_hours) = match key {
            RuleKey::SharedAccess => (Mode::Active, RuleAction::Flag, 2, 720, None),
            RuleKey::Pushing => (Mode::Active, RuleAction::Flag, 2, 24, None),
            RuleKey::Automation => (Mode::Active, RuleAction::Flag, 3, 120, None),
            RuleKey::OneSidedTrade => (Mode::Active, RuleAction::Flag, 2, 120, None),
            RuleKey::AllianceTreasury => (Mode::Active, RuleAction::Flag, 2, 72, None),
            // The rule itself makes findings lighter that friends often cause.
            RuleKey::ArrangedBattles => (Mode::Active, RuleAction::Flag, 3, 336, None),
            RuleKey::JointAttacks => (Mode::Active, RuleAction::Flag, 3, 336, None),
            RuleKey::Detours => (Mode::Active, RuleAction::Flag, 3, 336, None),
            RuleKey::HiddenAutomation => (Mode::Active, RuleAction::Flag, 3, 336, None),
            // The severity that the finding gets which opens the case.
            RuleKey::RepeatedNotes => (Mode::Active, RuleAction::Flag, 3, 336, None),
            RuleKey::RepeatedViolations => {
                (Mode::Active, RuleAction::TemporaryBan, 4, 336, Some(72))
            }
            // ANT-005: nobody is banned for good by a rule until staff say so.
            RuleKey::RepeatedBans => (Mode::Observe, RuleAction::PermanentBan, 5, 4_320, None),
        };
        Self {
            key,
            version: 0,
            mode,
            action,
            severity,
            window_hours,
            ban_hours,
            // ANT-005: a rhythm that is beyond a person is left to no person to judge, and
            // `may_ban_unseen` says which is. Gifts, loans and bad trades have
            // innocent reasons that only a person can see.
            strong_evidence: matches!(key, RuleKey::Automation),
            params: key
                .params()
                .iter()
                .map(|spec| (spec.name.to_string(), spec.default))
                .collect(),
        }
    }

    /// The name of the first field that is not acceptable.
    pub fn check(&self) -> Result<(), &'static str> {
        if self.key.needs_a_person() && (self.action.bans() || self.strong_evidence) {
            return Err(NEEDS_CONFIRMATION);
        }
        let (lowest, highest) = match self.key {
            // ANT-007: an address or a device alone never bans, whatever is set.
            RuleKey::SharedAccess => (RuleAction::Note, RuleAction::Flag),
            RuleKey::RepeatedNotes => (RuleAction::Flag, RuleAction::Flag),
            RuleKey::RepeatedViolations => (RuleAction::TemporaryBan, RuleAction::TemporaryBan),
            RuleKey::RepeatedBans => (RuleAction::PermanentBan, RuleAction::PermanentBan),
            _ => (RuleAction::Note, RuleAction::PermanentBan),
        };
        if !(lowest..=highest).contains(&self.action) {
            return Err("action");
        }
        let highest_severity = if self.key == RuleKey::SharedAccess {
            2
        } else {
            5
        };
        let lowest_severity = if self.key == RuleKey::RepeatedNotes {
            CASE_SEVERITY
        } else {
            1
        };
        if !(lowest_severity..=highest_severity).contains(&self.severity) {
            return Err("severity");
        }
        if !(1..=MAX_WINDOW_HOURS).contains(&self.window_hours) {
            return Err("window_hours");
        }
        match (self.action, self.ban_hours) {
            (RuleAction::TemporaryBan, Some(hours)) if (1..=MAX_BAN_HOURS).contains(&hours) => {}
            (RuleAction::TemporaryBan, _) | (_, Some(_)) => return Err("ban_hours"),
            _ => {}
        }
        if self.strong_evidence && !self.key.can_be_strong() {
            return Err("strong_evidence");
        }
        let specs = self.key.params();
        let valid = self.params.len() == specs.len()
            && specs.iter().all(|spec| {
                self.params
                    .get(spec.name)
                    .is_some_and(|value| (spec.min..=spec.max).contains(value))
            });
        if valid {
            Ok(())
        } else {
            Err("params")
        }
    }

    /// Rules are checked before they are used, so a missing number can only be
    /// one that this program does not know.
    pub fn param(&self, name: &str) -> i64 {
        self.params.get(name).copied().unwrap_or_else(|| {
            self.key
                .params()
                .iter()
                .find(|spec| spec.name == name)
                .map_or(0, |spec| spec.default)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_ban_nobody_for_good() {
        for key in RuleKey::ALL {
            let rule = Rule::default_for(*key);
            assert_eq!(rule.check(), Ok(()), "{key:?}");
            assert_eq!(RuleKey::parse(key.as_str()), Some(*key));
            if rule.action == RuleAction::PermanentBan {
                assert_eq!(rule.mode, Mode::Observe);
            }
            assert!((1..=200).contains(&key.ban_reason().len()));
        }
    }

    #[test]
    fn ant_007_a_shared_address_cannot_be_set_to_ban_or_to_count() {
        for action in [RuleAction::TemporaryBan, RuleAction::PermanentBan] {
            let rule = Rule {
                action,
                ban_hours: Some(1),
                ..Rule::default_for(RuleKey::SharedAccess)
            };
            assert_eq!(rule.check(), Err("action"));
        }
        let severe = Rule {
            severity: 3,
            ..Rule::default_for(RuleKey::SharedAccess)
        };
        assert_eq!(severe.check(), Err("severity"));
    }

    #[test]
    fn ant_005_only_automation_can_be_strong_evidence() {
        for key in RuleKey::ALL {
            let rule = Rule::default_for(*key);
            assert_eq!(rule.strong_evidence, *key == RuleKey::Automation);
            let strict = Rule {
                strong_evidence: true,
                ..rule
            };
            let expected = match key {
                RuleKey::Automation => Ok(()),
                key if key.needs_a_person() => Err(NEEDS_CONFIRMATION),
                _ => Err("strong_evidence"),
            };
            assert_eq!(strict.check(), expected, "{key:?}");
        }
    }

    #[test]
    fn what_players_give_each_other_never_bans_by_itself() {
        for key in [
            RuleKey::Pushing,
            RuleKey::OneSidedTrade,
            RuleKey::AllianceTreasury,
            RuleKey::ArrangedBattles,
            RuleKey::JointAttacks,
            RuleKey::Detours,
            RuleKey::HiddenAutomation,
        ] {
            for (action, ban_hours) in [
                (RuleAction::TemporaryBan, Some(24)),
                (RuleAction::PermanentBan, None),
            ] {
                let bans = Rule {
                    action,
                    ban_hours,
                    ..Rule::default_for(key)
                };
                assert_eq!(bans.check(), Err(NEEDS_CONFIRMATION), "{key:?}");
            }
        }
    }

    #[test]
    fn unknown_missing_and_extreme_numbers_are_refused() {
        let rule = Rule::default_for(RuleKey::Pushing);
        let mut unknown = rule.clone();
        unknown.params.insert("other".into(), 1);
        let mut missing = rule.clone();
        missing.params.remove("share_percent");
        let mut extreme = rule.clone();
        extreme.params.insert("share_percent".into(), 0);
        for wrong in [unknown, missing, extreme] {
            assert_eq!(wrong.check(), Err("params"));
        }
        for hours in [None, Some(0), Some(MAX_BAN_HOURS + 1)] {
            let ban = Rule {
                action: RuleAction::TemporaryBan,
                ban_hours: hours,
                ..Rule::default_for(RuleKey::Automation)
            };
            assert_eq!(ban.check(), Err("ban_hours"));
        }
        let long = Rule {
            window_hours: MAX_WINDOW_HOURS + 1,
            ..rule
        };
        assert_eq!(long.check(), Err("window_hours"));
    }
}
