//! How long somebody has to wait at a limit such as "three in a day".

/// SQL for the seconds until `window` seconds after `start` are over, as a
/// `BIGINT`. Zero or less if they are, and `NULL` without a start.
///
/// Never more than the window: a start can lie ahead of the clock by a moment,
/// because launch times are rounded to the second and because the clock can be
/// set back.
pub(crate) fn seconds_left(start: &str, window: &str) -> String {
    // LEAST passes over a NULL.
    format!(
        "CASE WHEN {start} IS NOT NULL THEN LEAST({window}::BIGINT, CEIL(EXTRACT(EPOCH FROM
            {start} + {window}::BIGINT * INTERVAL '1 second' - clock_timestamp())))::BIGINT END"
    )
}
