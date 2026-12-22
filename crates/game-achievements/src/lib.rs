#![forbid(unsafe_code)]

//! Rules of achievements and badges (ACH-001 to ACH-014).
//!
//! The catalogue itself is in the database, because staff can change it; steps
//! 161 and later seed it. What a player has done is counted there as well.

use std::collections::HashSet;

/// Badges a player can show on the profile (ACH-007).
pub const MAX_SHOWN_BADGES: usize = 3;
/// Bounds for what staff may set for one achievement (ACH-011).
pub const MAX_POINTS: i32 = 1_000;
pub const MAX_DARK_MATTER: i32 = 10_000;
/// What others see of a secret achievement until they earn it (ACH-006).
pub const SECRET_NAME: &str = "Secret";

/// Progress as shown: never more than the target.
pub fn shown_progress(value: i64, threshold: i64) -> i64 {
    value.clamp(0, threshold.max(0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeChoiceError {
    TooMany,
    Repeated,
}

/// The badges for the profile in their order. None at all is a choice too.
pub fn check_shown_badges(badges: &[i32]) -> Result<(), BadgeChoiceError> {
    if badges.len() > MAX_SHOWN_BADGES {
        return Err(BadgeChoiceError::TooMany);
    }
    if badges.iter().collect::<HashSet<_>>().len() != badges.len() {
        return Err(BadgeChoiceError::Repeated);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_stops_at_the_target() {
        assert_eq!(shown_progress(3, 10), 3);
        assert_eq!(shown_progress(12, 10), 10);
        assert_eq!(shown_progress(-1, 10), 0);
    }

    #[test]
    fn up_to_three_different_badges_are_shown() {
        assert_eq!(check_shown_badges(&[]), Ok(()));
        assert_eq!(check_shown_badges(&[4, 2, 9]), Ok(()));
        assert_eq!(
            check_shown_badges(&[1, 2, 3, 4]),
            Err(BadgeChoiceError::TooMany)
        );
        assert_eq!(check_shown_badges(&[1, 1]), Err(BadgeChoiceError::Repeated));
    }
}
