//! How many orders an account gives on the site, and in which manner. Only counts
//! of a day, for the rule about hidden programs (ANT-005).

use crate::{Database, StaffError};

/// What is added to the day of an account.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RequestCounts {
    pub user_id: i32,
    /// Days since 1970, UTC.
    pub day: i32,
    pub orders: i64,
    /// A bit for each kind of order that was given.
    pub ordered: i32,
    /// The same bits for the pages that were opened.
    pub opened: i32,
    pub prompt: i64,
    pub malformed: i64,
}

impl Database {
    /// Adds the counts, at most one for each account and day. Restricted accounts
    /// and bots are left out.
    pub async fn add_request_counts(&self, counts: &[RequestCounts]) -> Result<(), StaffError> {
        let column = |of: fn(&RequestCounts) -> i64| counts.iter().map(of).collect::<Vec<i64>>();
        let bits = |of: fn(&RequestCounts) -> i32| counts.iter().map(of).collect::<Vec<i32>>();
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO antiabuse_request_days AS known
                    (user_id, day, orders, ordered, opened, prompt, malformed)
                 SELECT added.user_id, DATE '1970-01-01' + added.day, added.orders, added.ordered,
                        added.opened, added.prompt, added.malformed
                 FROM UNNEST($1::INTEGER[], $2::INTEGER[], $3::BIGINT[], $4::INTEGER[],
                             $5::INTEGER[], $6::BIGINT[], $7::BIGINT[])
                    AS added (user_id, day, orders, ordered, opened, prompt, malformed)
                 JOIN users AS player ON player.id = added.user_id
                 WHERE NOT player.is_bot AND player.privacy_erased_at IS NULL
                   AND NOT player.privacy_erasure_pending AND NOT player.privacy_restriction_active
                 ORDER BY added.user_id, added.day
                 ON CONFLICT (user_id, day) DO UPDATE SET
                    orders = known.orders + EXCLUDED.orders,
                    ordered = known.ordered | EXCLUDED.ordered,
                    opened = known.opened | EXCLUDED.opened,
                    prompt = known.prompt + EXCLUDED.prompt,
                    malformed = known.malformed + EXCLUDED.malformed",
                &[
                    &bits(|one| one.user_id),
                    &bits(|one| one.day),
                    &column(|one| one.orders),
                    &bits(|one| one.ordered),
                    &bits(|one| one.opened),
                    &column(|one| one.prompt),
                    &column(|one| one.malformed),
                ],
            )
            .await?;
        Ok(())
    }
}
