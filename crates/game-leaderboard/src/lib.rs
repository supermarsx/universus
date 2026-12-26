#![forbid(unsafe_code)]

//! Rules of rankings and seasons (RNK-001 to RNK-010, ACH-008, ACH-009).
//!
//! Scores are stored by `platform-db`, and ranks are calculated by PostgreSQL.

use serde::{Deserialize, Serialize};

/// Entries on a page unless the request says otherwise (RNK-005).
pub const PAGE_SIZE: i64 = 50;
pub const MAX_PAGE_SIZE: i64 = 100;
/// Resources that earn one point (RNK-001).
pub const RESOURCES_PER_POINT: i64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScoreCategory {
    #[default]
    Total,
    Economy,
    Research,
    Military,
}

impl ScoreCategory {
    pub const ALL: [Self; 4] = [Self::Total, Self::Economy, Self::Research, Self::Military];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Total => "total",
            Self::Economy => "economy",
            Self::Research => "research",
            Self::Military => "military",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|category| category.key() == key)
    }
}

/// Whose scores are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Board {
    Players,
    Alliances,
}

impl Board {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Players => "players",
            Self::Alliances => "alliances",
        }
    }
}

/// The page, counted from 1, on which a rank stands.
pub const fn page_of_rank(rank: i64, page_size: i64) -> i64 {
    (rank - 1) / page_size + 1
}

/// What a season compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SeasonBasis {
    /// Points won since the start, so that newcomers have a chance.
    #[default]
    Gain,
    /// The score at the end.
    Score,
}

impl SeasonBasis {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Gain => "gain",
            Self::Score => "score",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        [Self::Gain, Self::Score]
            .into_iter()
            .find(|basis| basis.key() == key)
    }
}

/// A prize for every rank after the previous step, up to this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SeasonReward {
    pub to_rank: i32,
    pub dark_matter: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cosmetic: Option<String>,
}

const MAX_REWARD_STEPS: usize = 10;
const MAX_REWARDED_RANK: i32 = 1_000;
const MAX_SEASON_DARK_MATTER: i32 = 50_000;

/// Steps go down the ranking, and a worse rank never earns more.
pub fn season_rewards_are_valid(rewards: &[SeasonReward]) -> bool {
    rewards.len() <= MAX_REWARD_STEPS
        && rewards.iter().all(|step| {
            (1..=MAX_REWARDED_RANK).contains(&step.to_rank)
                && (0..=MAX_SEASON_DARK_MATTER).contains(&step.dark_matter)
                && (step.dark_matter > 0 || step.cosmetic.is_some())
                && step.cosmetic.as_ref().is_none_or(|code| {
                    code.len() <= 60
                        && code.starts_with(|c: char| c.is_ascii_lowercase())
                        && code
                            .bytes()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
                })
        })
        && rewards.windows(2).all(|pair| {
            pair[0].to_rank < pair[1].to_rank && pair[0].dark_matter >= pair[1].dark_matter
        })
}

pub fn season_reward(rewards: &[SeasonReward], rank: i32) -> Option<i32> {
    rewards
        .iter()
        .find(|step| rank <= step.to_rank)
        .map(|step| step.dark_matter)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: [SeasonReward; 2] = [
        SeasonReward {
            to_rank: 1,
            dark_matter: 5_000,
            cosmetic: None,
        },
        SeasonReward {
            to_rank: 10,
            dark_matter: 500,
            cosmetic: None,
        },
    ];

    #[test]
    fn names_are_read_back() {
        for category in ScoreCategory::ALL {
            assert_eq!(ScoreCategory::parse(category.key()), Some(category));
        }
        assert_eq!(ScoreCategory::parse("honour"), None);
        assert_eq!(SeasonBasis::parse("gain"), Some(SeasonBasis::Gain));
        assert_eq!(SeasonBasis::parse(""), None);
    }

    #[test]
    fn a_rank_has_one_page() {
        assert_eq!(page_of_rank(1, 50), 1);
        assert_eq!(page_of_rank(50, 50), 1);
        assert_eq!(page_of_rank(51, 50), 2);
    }

    #[test]
    fn each_rank_gets_its_step() {
        assert!(season_rewards_are_valid(&STEPS));
        assert_eq!(season_reward(&STEPS, 1), Some(5_000));
        assert_eq!(season_reward(&STEPS, 2), Some(500));
        assert_eq!(season_reward(&STEPS, 10), Some(500));
        assert_eq!(season_reward(&STEPS, 11), None);
        assert_eq!(season_reward(&[], 1), None);
    }

    #[test]
    fn rewards_that_make_no_sense_are_refused() {
        let step = |to_rank, dark_matter| SeasonReward {
            to_rank,
            dark_matter,
            cosmetic: None,
        };
        assert!(season_rewards_are_valid(&[SeasonReward {
            cosmetic: Some("veteran-avatar".into()),
            ..step(1, 0)
        }]));
        for bad in [
            vec![SeasonReward {
                cosmetic: Some("".into()),
                ..step(1, 0)
            }],
            vec![step(0, 5)],
            vec![step(1, 0)],
            vec![step(1, 50_001)],
            vec![step(1_001, 5)],
            vec![step(5, 5), step(5, 4)],
            vec![step(5, 5), step(6, 6)],
            vec![step(1, 1); 11],
        ] {
            assert!(!season_rewards_are_valid(&bad), "{bad:?}");
        }
    }

    #[test]
    fn a_reward_step_reads_as_the_admin_page_writes_it() {
        let step: SeasonReward =
            serde_json::from_str(r#"{"toRank": 3, "darkMatter": 100}"#).unwrap();
        assert_eq!((step.to_rank, step.dark_matter), (3, 100));
    }
}
