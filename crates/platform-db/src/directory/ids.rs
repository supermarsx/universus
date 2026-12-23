//! Numbers of rows that no other shard gives out.
//!
//! The counters of a shard run in blocks that the directory hands out once. So
//! accounts, planets and everything else keep their numbers when their universe
//! moves to another shard, and with them sessions, tokens and links.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use super::{fault, lock, DirectoryError, DirectoryResult, Registered, Shard, ShardRouter};

/// How many numbers a block has: of an INTEGER and of a BIGINT.
const BLOCK: i64 = 10_000_000;
const WIDE_BLOCK: i64 = 1_000_000_000_000;
/// The numbers stay exact in the browser.
const WIDE_LIMIT: i64 = 9_007_199_254_740_991;
const CHECK_INTERVAL: Duration = Duration::from_secs(60);
/// The last whole block of an INTEGER.
pub(crate) const LAST_BLOCK: i32 = 213;

pub(crate) struct Counter {
    pub(crate) table: String,
    pub(crate) wide: bool,
    pub(crate) last: i64,
    pub(crate) upper: i64,
}

/// The counters of all tables of a database.
pub(crate) async fn read_counters(
    game: &impl deadpool_postgres::GenericClient,
) -> Result<Vec<Counter>, tokio_postgres::Error> {
    Ok(game
        .query("SELECT * FROM shard_id_counters()", &[])
        .await?
        .iter()
        .map(|row| Counter {
            table: row.get("table_name"),
            wide: row.get("wide"),
            last: row.get("last"),
            upper: row.get("upper"),
        })
        .collect())
}

impl Counter {
    pub(crate) fn size(&self) -> i64 {
        if self.wide {
            WIDE_BLOCK
        } else {
            BLOCK
        }
    }

    /// The block of the last number, or the first one.
    fn block(&self) -> i32 {
        ((self.last - 1).max(0) / self.size()) as i32
    }

    /// Whether it runs in a block, and not up to the end of the type.
    pub(crate) fn is_started(&self) -> bool {
        self.upper % self.size() == 0
    }

    /// The block it runs in, also before its first number.
    pub(crate) fn used_block(&self) -> i32 {
        if self.is_started() {
            (self.upper / self.size() - 1) as i32
        } else {
            self.block()
        }
    }

    /// Not in a block yet, or at the last quarter of it.
    fn needs_block(&self) -> bool {
        !self.is_started() || self.last > self.upper - self.size() / 4
    }

    pub(crate) fn bounds(&self, block: i32) -> DirectoryResult<(i64, i64)> {
        let (first, last) = (
            i64::from(block) * self.size() + 1,
            (i64::from(block) + 1) * self.size(),
        );
        let limit = if self.wide {
            WIDE_LIMIT
        } else {
            i64::from(i32::MAX)
        };
        if last > limit {
            return Err(DirectoryError::Refused(format!(
                "no numbers are left for rows of {}",
                self.table
            )));
        }
        Ok((first, last))
    }
}

/// Which block each counter goes on in, and which blocks are taken for that.
/// `taken` has all blocks of these tables with their shards.
fn choose(
    counters: &[Counter],
    taken: &HashMap<String, BTreeMap<i32, String>>,
    shard_id: &str,
    is_first: bool,
) -> (Vec<i32>, Vec<(String, i32)>) {
    let (mut chosen, mut claims) = (Vec::new(), Vec::new());
    let nothing = BTreeMap::new();
    for counter in counters {
        let blocks = taken.get(&counter.table).unwrap_or(&nothing);
        let here = counter.block();
        let owned = |block: &i32| blocks.get(block).is_some_and(|owner| owner == shard_id);
        let started = counter.is_started();
        // Taken before, but the service ended before the counter was told.
        let waiting = blocks
            .iter()
            .filter(|(block, owner)| *owner == shard_id && (**block > here || !started))
            .map(|(block, _)| *block)
            .max()
            .filter(|block| *block >= here);
        let block = if let Some(block) = waiting {
            block
        } else if is_first && !started && (0..=here).all(|block| !blocks.contains_key(&block)) {
            // What a single database has used so far stays its own.
            claims.extend((0..=here).map(|block| (counter.table.clone(), block)));
            here
        } else {
            debug_assert!(started || !owned(&here));
            // The first block is always that of the first shard.
            let next = blocks.keys().next_back().map_or(1, |last| last + 1).max(1);
            claims.push((counter.table.clone(), next));
            next
        };
        chosen.push(block);
    }
    (chosen, claims)
}

impl ShardRouter {
    /// Gives every counter of the shard a block, and the next one in time.
    pub(super) async fn give_numbers(
        &self,
        shard: &Shard,
        registered: &Registered,
    ) -> DirectoryResult<()> {
        if self.only_shard().is_some()
            || lock(&shard.numbers_checked).is_some_and(|at| at.elapsed() < CHECK_INTERVAL)
        {
            return Ok(());
        }
        let is_first = registered.ordinals.get(shard.shard_id()) == Some(&0);
        let mut client = self.inner.directory.pool.get().await.map_err(fault)?;
        let transaction = client.transaction().await.map_err(fault)?;
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock(hashtextextended('universus:directory-numbers', 0))",
                &[],
            )
            .await
            .map_err(fault)?;
        let game = shard.database.pool.get().await.map_err(fault)?;
        let counters: Vec<Counter> = read_counters(&game)
            .await
            .map_err(fault)?
            .into_iter()
            .filter(Counter::needs_block)
            .collect();
        if !counters.is_empty() {
            let mut taken: HashMap<String, BTreeMap<i32, String>> = HashMap::new();
            for row in transaction
                .query(
                    "SELECT table_name, block, shard_id FROM directory_id_blocks",
                    &[],
                )
                .await
                .map_err(fault)?
            {
                taken
                    .entry(row.get("table_name"))
                    .or_default()
                    .insert(row.get("block"), row.get("shard_id"));
            }
            if !is_first && taken.is_empty() {
                return Err(DirectoryError::Unavailable(
                    "the first shard has to answer once before others get numbers for their rows"
                        .to_string(),
                ));
            }
            let (chosen, claims) = choose(&counters, &taken, shard.shard_id(), is_first);
            let bounds = counters
                .iter()
                .zip(&chosen)
                .map(|(counter, block)| counter.bounds(*block))
                .collect::<DirectoryResult<Vec<_>>>()?;
            let (tables, blocks): (Vec<String>, Vec<i32>) = claims.into_iter().unzip();
            transaction
                .execute(
                    "INSERT INTO directory_id_blocks (table_name, block, shard_id)
                     SELECT taken.table_name, taken.block, $3
                     FROM unnest($1::TEXT[], $2::INTEGER[]) AS taken (table_name, block)",
                    &[&tables, &blocks, &shard.shard_id()],
                )
                .await
                .map_err(fault)?;
            transaction.commit().await.map_err(fault)?;
            let names: Vec<&str> = counters
                .iter()
                .map(|counter| counter.table.as_str())
                .collect();
            let (first, last): (Vec<i64>, Vec<i64>) = bounds.into_iter().unzip();
            game.execute(
                "SELECT shard_use_id_block(given.table_name, given.first, given.last)
                 FROM unnest($1::TEXT[], $2::BIGINT[], $3::BIGINT[])
                      AS given (table_name, first, last)",
                &[&names, &first, &last],
            )
            .await
            .map_err(fault)?;
            if let Some(at) = names.iter().position(|name| *name == "chat_channels") {
                if !is_first {
                    game.execute("SELECT shard_renumber_unused_channels($1)", &[&first[at]])
                        .await
                        .map_err(fault)?;
                }
            }
        }
        *lock(&shard.numbers_checked) = Some(Instant::now());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter(last: i64, upper: i64) -> Counter {
        Counter {
            table: "users".to_string(),
            wide: false,
            last,
            upper,
        }
    }

    fn taken(blocks: &[(i32, &str)]) -> HashMap<String, BTreeMap<i32, String>> {
        HashMap::from([(
            "users".to_string(),
            blocks
                .iter()
                .map(|(block, shard)| (*block, shard.to_string()))
                .collect(),
        )])
    }

    const FREE: i64 = i32::MAX as i64;

    #[test]
    fn a_counter_asks_for_a_block_at_first_and_before_the_last_one_ends() {
        assert!(counter(0, FREE).needs_block());
        assert!(!counter(5, BLOCK).needs_block());
        assert!(!counter(BLOCK * 3 / 4, BLOCK).needs_block());
        assert!(counter(BLOCK * 3 / 4 + 1, BLOCK).needs_block());
    }

    #[test]
    fn the_first_shard_keeps_all_it_has_used() {
        let used = [counter(2 * BLOCK + 7, FREE)];
        let (chosen, claims) = choose(&used, &HashMap::new(), "shard-1", true);
        assert_eq!(chosen, [2]);
        assert_eq!(claims.len(), 3);
    }

    #[test]
    fn another_shard_starts_in_a_block_of_its_own_even_with_rows() {
        let known = taken(&[(0, "shard-1")]);
        for last in [0, 12] {
            let (chosen, claims) = choose(&[counter(last, FREE)], &known, "shard-2", false);
            assert_eq!(chosen, [1]);
            assert_eq!(claims, [("users".to_string(), 1)]);
        }
    }

    #[test]
    fn a_block_that_was_taken_but_not_used_is_used() {
        let known = taken(&[(0, "shard-1"), (1, "shard-2"), (2, "shard-1")]);
        let nearly_full = [counter(BLOCK - 1, BLOCK)];
        let (chosen, claims) = choose(&nearly_full, &known, "shard-1", true);
        assert_eq!((chosen.as_slice(), claims.len()), ([2].as_slice(), 0));
        let (chosen, claims) = choose(&[counter(3, FREE)], &known, "shard-2", false);
        assert_eq!((chosen.as_slice(), claims.len()), ([1].as_slice(), 0));
    }

    #[test]
    fn the_next_block_is_behind_all_others() {
        let known = taken(&[(0, "shard-1"), (1, "shard-2")]);
        let (chosen, _) = choose(&[counter(BLOCK, BLOCK)], &known, "shard-1", true);
        assert_eq!(chosen, [2]);
        assert!(counter(1, FREE).bounds(213).is_ok());
        assert!(counter(1, FREE).bounds(214).is_err());
    }
}
