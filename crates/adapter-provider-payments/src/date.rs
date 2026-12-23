//! RFC 3339 times, as the gateways write and expect them.

use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// Seconds since 1970. A fraction of a second is cut off.
pub(crate) fn from_rfc3339(text: &str) -> Option<i64> {
    OffsetDateTime::parse(text, &Rfc3339)
        .ok()
        .map(OffsetDateTime::unix_timestamp)
}

/// `2026-12-22T10:00:00`, always in UTC. The caller appends the offset, because
/// `Z` and `+00:00` mean the same and each gateway has its own habit.
pub(crate) fn utc(seconds: i64) -> Option<String> {
    let text = OffsetDateTime::from_unix_timestamp(seconds)
        .ok()?
        .to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .ok()?;
    text.strip_suffix('Z').map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The expected values come from chrono 0.4.43, which did this before.
    #[test]
    fn reads_what_gateways_send() {
        for (text, seconds) in [
            ("2016-02-18T20:01:35Z", Some(1_455_825_695)),
            ("2016-02-18T20:01:35.987Z", Some(1_455_825_695)),
            ("2026-12-22T10:00:00+01:00", Some(1_797_930_000)),
            ("2026-12-22T10:00:00-05:30", Some(1_797_953_400)),
            ("2024-02-29T00:00:00+00:00", Some(1_709_164_800)),
            ("1969-12-31T23:59:59.5Z", Some(-1)),
            ("2026-02-29T00:00:00Z", None),
            ("2026-12-22T10:00:00", None),
            ("2026-12-22", None),
            ("1797930000", None),
            ("", None),
        ] {
            assert_eq!(from_rfc3339(text), seconds, "{text}");
        }
    }

    #[test]
    fn writes_utc() {
        assert_eq!(utc(0).unwrap(), "1970-01-01T00:00:00");
        assert_eq!(utc(1_797_930_000).unwrap(), "2026-12-22T09:00:00");
        assert_eq!(utc(-1).unwrap(), "1969-12-31T23:59:59");
        assert_eq!(utc(i64::MAX), None);
    }
}
