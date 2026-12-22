//! Rules of the marketplace (MKT-002, MKT-009, MKT-010). No state: listings are
//! rows in PostgreSQL, kept by `platform-db`.

use std::fmt;
use std::str::FromStr;

/// Largest amount on either side of a listing.
pub const MAX_AMOUNT: i64 = 1_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resource {
    Metal,
    Crystal,
    Deuterium,
}

impl Resource {
    pub const ALL: [Self; 3] = [Self::Metal, Self::Crystal, Self::Deuterium];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Metal => "metal",
            Self::Crystal => "crystal",
            Self::Deuterium => "deuterium",
        }
    }

    /// Worth of one unit. 3 metal, 2 crystal and 1 deuterium are worth the same.
    pub const fn unit_value(self) -> i64 {
        match self {
            Self::Metal => 2,
            Self::Crystal => 3,
            Self::Deuterium => 6,
        }
    }

    /// `amount` of this resource as metal, crystal and deuterium.
    pub fn amounts(self, amount: i64) -> [i64; 3] {
        Self::ALL.map(|resource| if resource == self { amount } else { 0 })
    }
}

impl fmt::Display for Resource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Resource {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|resource| resource.as_str() == name)
            .ok_or_else(|| format!("unknown resource: {name}"))
    }
}

/// What is offered for what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terms {
    pub offered: Resource,
    pub offered_amount: i64,
    pub wanted: Resource,
    pub wanted_amount: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermsError {
    SameResource,
    Amount,
    /// Too far from the reference ratio.
    Price,
}

impl fmt::Display for TermsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SameResource => "Offer one resource for a different one",
            Self::Amount => "Amounts must be whole numbers from 1 to 1,000,000,000,000",
            Self::Price => {
                "The price is too far from the reference of 3 metal : 2 crystal : 1 deuterium"
            }
        })
    }
}

impl Terms {
    fn values(self) -> (i128, i128) {
        (
            i128::from(self.offered_amount) * i128::from(self.offered.unit_value()),
            i128::from(self.wanted_amount) * i128::from(self.wanted.unit_value()),
        )
    }

    /// `max_factor_milli` is 2000 for "at most twice as dear or cheap".
    pub fn check(self, max_factor_milli: i64) -> Result<(), TermsError> {
        if self.offered == self.wanted {
            return Err(TermsError::SameResource);
        }
        if [self.offered_amount, self.wanted_amount]
            .iter()
            .any(|amount| !(1..=MAX_AMOUNT).contains(amount))
        {
            return Err(TermsError::Amount);
        }
        let (offered, wanted) = self.values();
        let factor = i128::from(max_factor_milli);
        if offered.max(wanted) * 1_000 > offered.min(wanted) * factor {
            return Err(TermsError::Price);
        }
        Ok(())
    }

    /// Value the buyer pays per 1000 of value received. 1000 is the reference.
    pub fn price_milli(self) -> i64 {
        let (offered, wanted) = self.values();
        i64::try_from(wanted * 1_000 / offered.max(1)).unwrap_or(i64::MAX)
    }
}

/// The seller's fee in the offered resource, rounded down. `percent_milli` is
/// 10,000 for 10%.
pub fn fee(amount: i64, percent_milli: i64) -> i64 {
    let fee = i128::from(amount) * i128::from(percent_milli) / 100_000;
    i64::try_from(fee).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(offered: Resource, amount: i64, wanted: Resource, price: i64) -> Terms {
        Terms {
            offered,
            offered_amount: amount,
            wanted,
            wanted_amount: price,
        }
    }

    #[test]
    fn mkt_010_the_reference_is_three_two_one() {
        use Resource::{Crystal, Deuterium, Metal};
        for even in [
            terms(Metal, 3_000, Crystal, 2_000),
            terms(Crystal, 2_000, Deuterium, 1_000),
            terms(Deuterium, 1_000, Metal, 3_000),
        ] {
            assert_eq!(even.price_milli(), 1_000);
            assert_eq!(even.check(1_000), Ok(()));
        }
    }

    #[test]
    fn mkt_010_the_factor_bounds_both_directions() {
        use Resource::{Crystal, Metal};
        for (price, allowed) in [
            (999, false),
            (1_000, true),
            (2_000, true),
            (4_000, true),
            (4_001, false),
        ] {
            let result = terms(Metal, 3_000, Crystal, price).check(2_000);
            assert_eq!(result.is_ok(), allowed, "{price}: {result:?}");
        }
    }

    #[test]
    fn mkt_002_two_different_resources_and_real_amounts() {
        use Resource::{Crystal, Metal};
        assert_eq!(
            terms(Metal, 10, Metal, 10).check(2_000),
            Err(TermsError::SameResource)
        );
        for (amount, price) in [(0, 5), (5, 0), (-5, -5), (i64::MAX, i64::MAX)] {
            assert_eq!(
                terms(Metal, amount, Crystal, price).check(2_000),
                Err(TermsError::Amount)
            );
        }
        let largest = terms(Metal, MAX_AMOUNT, Crystal, MAX_AMOUNT);
        assert_eq!(largest.check(2_000), Ok(()));
    }

    #[test]
    fn mkt_009_the_fee_is_rounded_down() {
        assert_eq!(fee(1_000, 10_000), 100);
        assert_eq!(fee(9, 10_000), 0);
        assert_eq!(fee(1_000, 0), 0);
        assert_eq!(fee(1_000, 2_500), 25);
        assert_eq!(fee(MAX_AMOUNT, 100_000), MAX_AMOUNT);
    }

    #[test]
    fn names_are_read_back() {
        for resource in Resource::ALL {
            assert_eq!(resource.as_str().parse(), Ok(resource));
        }
        assert!("dark_matter".parse::<Resource>().is_err());
        assert_eq!(Resource::Crystal.amounts(7), [0, 7, 0]);
    }
}
