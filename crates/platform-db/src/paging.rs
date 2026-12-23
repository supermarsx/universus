//! Pages of lists.
//!
//! The number of a row does not tell its age. Each shard gives numbers out of a
//! range of its own, so after a universe was on another shard for a while, what
//! came into being there has higher numbers than what has come since. Lists go
//! by time, and by the number where times are equal. What continues a page is
//! still the number of its last row.

/// The condition for rows that come after the row `cursor` in a list with the
/// newest first, ordered by `{row}{time} DESC, {row}id DESC`. `row` is the name
/// of the table in the query with a dot, or nothing. Every row meets it if the
/// cursor is null.
///
/// If the row of the cursor is gone, the page goes on from the last one with a
/// lower number.
pub(crate) fn older_than(table: &str, row: &str, time: &str, cursor: &str) -> String {
    beyond(table, row, time, cursor, '<', "DESC")
}

/// The same for a list with the oldest first.
pub(crate) fn newer_than(table: &str, row: &str, time: &str, cursor: &str) -> String {
    beyond(table, row, time, cursor, '>', "ASC")
}

fn beyond(table: &str, row: &str, time: &str, cursor: &str, sign: char, way: &str) -> String {
    format!(
        "({cursor} IS NULL OR ({row}{time}, {row}id) {sign} (
             COALESCE((SELECT last.{time} FROM {table} AS last WHERE last.id = {cursor}),
                      (SELECT last.{time} FROM {table} AS last WHERE last.id {sign} {cursor}
                       ORDER BY last.id {way} LIMIT 1)),
             {cursor}))"
    )
}
