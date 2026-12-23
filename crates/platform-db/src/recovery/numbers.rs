//! No number that may be known outside is given out again (BKP-005).
//!
//! Numbers of accounts, messages and orders given out after the chosen moment are
//! in unsubscribe links, in old tokens and at payment gateways. The next person
//! who signs up must not get one of them.
//!
//! The lost copy says how far the counters had got, up to its last archived
//! change. What was used in the time after that is only known by its limit, see
//! [`FASTEST`]. With several shards the numbers come in blocks that the directory
//! hands out, and a restore can take back what the directory, a shard or both
//! know about them. So every restored shard goes on in a new block, behind every
//! block that anybody can have got.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use serde_json::{json, Value};

use super::text;
use crate::directory::ids::{read_counters, Counter, LAST_BLOCK};
use crate::{Database, DbResult};

/// Rows per second that one table can get. PostgreSQL 16 on eight cores made 7,200
/// single commits per second, and 13,700 without waiting for the disk.
const FASTEST: i64 = 20_000;
/// On top, for a statement that writes many rows at once.
const AT_ONCE: i64 = 10_000_000;
/// Clocks of two machines differ.
const CLOCKS: Duration = Duration::from_secs(60);
/// When everything is known.
const SPARE_NUMBERS: i64 = 100_000;
const SPARE_UNIVERSES: i64 = 100;
/// Staff can start 30 universes an hour.
const UNIVERSES_PER_HOUR: i64 = 100;
/// The game needs blocks to go on. A restore may not use the last ones.
const BLOCKS_KEPT: i32 = 50;

/// More numbers than anybody can have used in a time that nothing is known about.
/// `None` if there is no such time.
pub(super) fn margin(unknown: Option<Duration>) -> i64 {
    match unknown {
        None => SPARE_NUMBERS,
        Some(time) => AT_ONCE + FASTEST * seconds(time + CLOCKS),
    }
}

fn seconds(time: Duration) -> i64 {
    i64::try_from(time.as_secs()).unwrap_or(i64::MAX / FASTEST / 2)
}

fn too_many(what: &str) -> String {
    format!(
        "{what}: so much time lies between the last known change and the end that the numbers for \
         new rows would run out. If the services stopped earlier, restore again and say when: \
         recover.sh restore ... --lost-until 2026-12-22T18:30:00Z"
    )
}

/// A shard whose counters may be wrong, or that knows what the directory lost.
pub struct ShardNumbers<'a> {
    pub shard_id: &'a str,
    pub database: &'a Database,
    pub lost: Option<&'a Database>,
    /// Not restored means that its own counters are right.
    pub is_restored: bool,
    /// The time about which not even `lost` knows anything.
    pub unknown: Option<Duration>,
}

/// What is known about the counter of one table on one shard.
#[derive(Debug, Clone, Copy)]
struct Known {
    /// The block it is in, by the best copy.
    block: i32,
    /// Blocks that the shard can have taken after that.
    unseen: i32,
}

fn known(counters: &[&Counter], unknown: Option<Duration>, is_restored: bool) -> Option<Known> {
    let best = counters
        .iter()
        .max_by_key(|counter| (counter.used_block(), counter.last))?;
    let block = best.used_block();
    let mut unseen = 0;
    if let (true, Some(_)) = (is_restored, unknown) {
        // A shard takes its next block when three quarters of one are used.
        // One without a row yet says 0, wherever its block is.
        let start = i64::from(block) * best.size();
        let needed = best.last.max(start) + margin(unknown) + best.size() / 4;
        let end = start + best.size();
        let more = (needed - end).max(0);
        unseen = i32::try_from((more + best.size() - 1) / best.size()).unwrap_or(i32::MAX / 4);
    }
    Some(Known { block, unseen })
}

/// The first block that nobody can have used. `listed` are the blocks that a
/// directory knows of; `is_complete` says that it knows of all.
fn first_free(listed: impl Iterator<Item = i32>, shards: &[Known], is_complete: bool) -> i32 {
    let seen = listed
        .chain(shards.iter().map(|shard| shard.block))
        .max()
        .unwrap_or(0);
    let unseen = if is_complete {
        0
    } else {
        shards
            .iter()
            .fold(0_i32, |sum, shard| sum.saturating_add(shard.unseen))
    };
    seen.saturating_add(unseen).saturating_add(1)
}

type Blocks = BTreeMap<(String, i32), String>;

async fn listed(client: &impl deadpool_postgres::GenericClient) -> DbResult<Blocks> {
    Ok(client
        .query(
            "SELECT table_name, block, shard_id FROM directory_id_blocks",
            &[],
        )
        .await
        .map_err(text)?
        .iter()
        .map(|row| {
            (
                (row.get("table_name"), row.get("block")),
                row.get("shard_id"),
            )
        })
        .collect())
}

impl Database {
    /// On a restored database, before anything writes into it: moves every counter on,
    /// except those that run in a block. [`Database::give_fresh_blocks`] gives them
    /// another one.
    pub async fn skip_numbers_after_restore(
        &self,
        lost: Option<&Database>,
        unknown: Option<Duration>,
    ) -> DbResult<i64> {
        let mut client = self.recovery_client().await?;
        let transaction = client.transaction().await.map_err(text)?;
        if let Some(lost) = lost {
            super::same_database(&transaction, &lost.recovery_client().await?).await?;
        }
        const COUNTERS: &str = "SELECT sequencename::TEXT AS name, COALESCE(last_value, 0) AS last
                                FROM pg_sequences WHERE schemaname = 'public'";
        let (mut names, mut reached) = (Vec::<String>::new(), Vec::<i64>::new());
        if let Some(lost) = lost {
            for row in lost
                .recovery_client()
                .await?
                .query(COUNTERS, &[])
                .await
                .map_err(text)?
            {
                names.push(row.get("name"));
                reached.push(row.get("last"));
            }
        }
        let universes = SPARE_UNIVERSES
            + unknown.map_or(0, |time| (seconds(time) / 3600 + 1) * UNIVERSES_PER_HOUR);
        let moved = transaction
            .query(
                "WITH counters AS (
                     SELECT counter.sequencename, counter.max_value,
                            GREATEST(COALESCE(counter.last_value, 0), COALESCE(lost.last, 0))
                            + CASE WHEN counter.sequencename LIKE 'universes%'
                                   THEN $3::BIGINT ELSE $4::BIGINT END AS target
                     FROM pg_sequences AS counter
                     LEFT JOIN unnest($1::TEXT[], $2::BIGINT[]) AS lost (name, last)
                            ON lost.name = counter.sequencename
                     WHERE counter.schemaname = 'public' AND counter.increment_by > 0
                       AND (counter.max_value % 10000000 <> 0
                            OR counter.sequencename LIKE 'universes%'))
                 SELECT sequencename::TEXT AS name,
                        setval(format('public.%I', sequencename)::REGCLASS,
                               LEAST(max_value, target)) AS last,
                        max_value = 2147483647 AND target > max_value - $5::BIGINT AS is_scarce
                 FROM counters",
                &[
                    &names,
                    &reached,
                    &universes,
                    &margin(unknown),
                    &(i64::from(BLOCKS_KEPT) * AT_ONCE),
                ],
            )
            .await
            .map_err(text)?;
        if let Some(scarce) = moved.iter().find(|row| row.get("is_scarce")) {
            return Err(too_many(&scarce.get::<_, String>("name")));
        }
        transaction.commit().await.map_err(text)?;
        Ok(moved.len() as i64)
    }

    /// On the directory: gives every restored shard a new block for each table, and
    /// brings the list of blocks up to date if the directory was restored itself.
    /// `is_restored` is about the directory. Nothing happens with a single database
    /// that never had others beside it.
    pub async fn give_fresh_blocks(
        &self,
        is_restored: bool,
        lost: Option<&Database>,
        shards: &[ShardNumbers<'_>],
    ) -> DbResult<Value> {
        let mut client = self.recovery_client().await?;
        let transaction = client.transaction().await.map_err(text)?;
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock(hashtextextended('universus:directory-numbers', 0))",
                &[],
            )
            .await
            .map_err(text)?;
        let here = listed(&transaction).await?;
        let mut blocks = here.clone();
        if let Some(lost) = lost {
            let lost = lost.recovery_client().await?;
            for (block, shard_id) in listed(&lost).await? {
                blocks.entry(block).or_insert(shard_id);
            }
            // A shard that was added in the lost time.
            let of_lost = lost
                .query(
                    "SELECT to_jsonb(directory_shards)::TEXT AS line FROM directory_shards",
                    &[],
                )
                .await
                .map_err(text)?;
            let lines: Vec<String> = of_lost.iter().map(|row| row.get("line")).collect();
            transaction
                .execute(
                    "INSERT INTO directory_shards
                     SELECT shard.* FROM unnest($1::TEXT[]) AS line,
                            jsonb_populate_record(NULL::directory_shards, line::JSONB) AS shard
                     ON CONFLICT DO NOTHING",
                    &[&lines],
                )
                .await
                .map_err(text)?;
        }
        let ordinals: HashMap<String, i32> = transaction
            .query("SELECT shard_id, ordinal FROM directory_shards", &[])
            .await
            .map_err(text)?
            .iter()
            .map(|row| (row.get(0), row.get(1)))
            .collect();

        // By shard, as it is now and as it was in the end.
        let mut counters: Vec<HashMap<String, Vec<Counter>>> = Vec::new();
        for shard in shards {
            let mut of_shard: HashMap<String, Vec<Counter>> = HashMap::new();
            for database in [Some(shard.database), shard.lost].into_iter().flatten() {
                let game = database.recovery_client().await?;
                let read = read_counters(&game)
                    .await
                    .map_err(|error| format!("shard {}: {}", shard.shard_id, text(error)))?;
                for counter in read {
                    of_shard
                        .entry(counter.table.clone())
                        .or_default()
                        .push(counter);
                }
            }
            counters.push(of_shard);
        }
        if blocks.is_empty() && shards.len() < 2 {
            return Ok(Value::Null);
        }
        if let Some(unknown) = shards
            .iter()
            .find(|shard| !ordinals.contains_key(shard.shard_id))
        {
            return Err(format!(
                "the directory does not know {} yet; restore to a time after it was added",
                unknown.shard_id
            ));
        }
        if is_restored {
            // What the shards use belongs to them, whatever the directory forgot.
            for (shard, of_shard) in shards.iter().zip(&counters) {
                for counter in of_shard.values().flatten().filter(|one| one.is_started()) {
                    let place = (counter.table.clone(), counter.used_block());
                    let owner = blocks
                        .entry(place)
                        .or_insert_with(|| shard.shard_id.to_string());
                    if owner != shard.shard_id {
                        return Err(format!(
                            "{owner} and {} both number {} in block {}; one of them was restored \
                             under a wrong name",
                            shard.shard_id,
                            counter.table,
                            counter.used_block()
                        ));
                    }
                }
            }
        }

        let tables: BTreeSet<&String> = counters.iter().flat_map(HashMap::keys).collect();
        let mut fresh: Vec<Vec<(String, i64, i64)>> = shards.iter().map(|_| Vec::new()).collect();
        let mut left = i32::MAX;
        for table in tables {
            let facts: Vec<Known> = shards
                .iter()
                .zip(&counters)
                .filter_map(|(shard, of_shard)| {
                    let copies: Vec<&Counter> = of_shard.get(table)?.iter().collect();
                    known(&copies, shard.unknown, shard.is_restored)
                })
                .collect();
            let taken = blocks
                .range((table.clone(), i32::MIN)..=(table.clone(), i32::MAX))
                .map(|((_, block), _)| *block);
            let mut next = first_free(taken, &facts, !is_restored);
            for (at, shard) in shards.iter().enumerate() {
                let Some(counter) = counters[at].get(table).and_then(|copies| copies.first())
                else {
                    continue;
                };
                if !shard.is_restored {
                    continue;
                }
                if !counter.wide {
                    left = left.min(LAST_BLOCK.saturating_sub(next));
                    if left < BLOCKS_KEPT {
                        return Err(too_many(table));
                    }
                }
                let (from, to) = counter.bounds(next).map_err(|error| error.to_string())?;
                blocks.insert((table.clone(), next), shard.shard_id.to_string());
                fresh[at].push((table.clone(), from, to));
                next += 1;
            }
        }

        let (mut names, mut numbers, mut owners) = (Vec::new(), Vec::new(), Vec::new());
        for ((table, block), shard_id) in &blocks {
            if !here.contains_key(&(table.clone(), *block)) {
                names.push(table.as_str());
                numbers.push(*block);
                owners.push(shard_id.as_str());
            }
        }
        transaction
            .execute(
                "INSERT INTO directory_id_blocks (table_name, block, shard_id)
                 SELECT * FROM unnest($1::TEXT[], $2::INTEGER[], $3::TEXT[])",
                &[&names, &numbers, &owners],
            )
            .await
            .map_err(text)?;
        // The list first: a block that is listed and not used does no harm.
        transaction.commit().await.map_err(text)?;

        let mut moved = serde_json::Map::new();
        for ((shard, of_shard), given) in shards.iter().zip(&counters).zip(&fresh) {
            if given.is_empty() {
                continue;
            }
            let tables: Vec<&str> = given.iter().map(|(table, ..)| table.as_str()).collect();
            let from: Vec<i64> = given.iter().map(|(_, from, _)| *from).collect();
            let to: Vec<i64> = given.iter().map(|(.., to)| *to).collect();
            let mut game = shard.database.recovery_client().await?;
            let changes = game.transaction().await.map_err(text)?;
            changes
                .execute(
                    "SELECT shard_use_id_block(given.table_name, given.first, given.last)
                     FROM unnest($1::TEXT[], $2::BIGINT[], $3::BIGINT[])
                          AS given (table_name, first, last)",
                    &[&tables, &from, &to],
                )
                .await
                .map_err(text)?;
            // As when a shard gets its very first block.
            let channels = tables.iter().position(|table| *table == "chat_channels");
            let is_new = of_shard
                .get("chat_channels")
                .and_then(|copies| copies.first())
                .is_some_and(|counter| !counter.is_started());
            if let (Some(at), true, true) =
                (channels, is_new, ordinals.get(shard.shard_id) != Some(&0))
            {
                changes
                    .execute("SELECT shard_renumber_unused_channels($1)", &[&from[at]])
                    .await
                    .map_err(text)?;
            }
            changes.commit().await.map_err(text)?;
            moved.insert(shard.shard_id.to_string(), given.len().into());
        }
        Ok(json!({
            "newBlocks": moved, "blocksRemembered": names.len(),
            "blocksLeft": if left == i32::MAX { Value::Null } else { left.into() },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: i64 = 10_000_000;

    fn counter(last: i64, upper: i64) -> Counter {
        Counter {
            table: "users".to_string(),
            wide: false,
            last,
            upper,
        }
    }

    #[test]
    fn a_shard_that_was_not_restored_knows_its_block() {
        let counter = counter(12 * SIZE + 5, 13 * SIZE);
        let hour = Some(Duration::from_secs(3600));
        let fact = known(&[&counter], hour, false).unwrap();
        assert_eq!((fact.block, fact.unseen), (12, 0));
    }

    #[test]
    fn the_unknown_time_counts_with_the_fastest_use() {
        let now = counter(5, SIZE);
        let fact = known(&[&now], Some(Duration::from_secs(3600)), true).unwrap();
        // 3,660 s with 20,000 each and a block at once: 83.2 million numbers.
        assert_eq!((fact.block, fact.unseen), (0, 8));
        let everything_known = known(&[&now], None, true).unwrap();
        assert_eq!(everything_known.unseen, 0);
    }

    #[test]
    fn a_block_without_a_row_can_have_been_used_up_too() {
        let empty = counter(0, 6 * SIZE);
        let fact = known(&[&empty], Some(Duration::ZERO), true).unwrap();
        assert_eq!((fact.block, fact.unseen), (5, 1));
    }

    #[test]
    fn the_copy_that_got_further_counts() {
        let (restored, lost) = (counter(5, SIZE), counter(7 * SIZE + 1, 8 * SIZE));
        let fact = known(&[&restored, &lost], None, true).unwrap();
        assert_eq!(fact.block, 7);
    }

    #[test]
    fn a_new_block_is_behind_everything_seen_and_unseen() {
        let shards = [
            Known {
                block: 4,
                unseen: 2,
            },
            Known {
                block: 1,
                unseen: 3,
            },
        ];
        assert_eq!(first_free([0, 1, 2].into_iter(), &shards, false), 10);
        // A directory that was not restored lists all blocks that were taken.
        assert_eq!(first_free([0, 1, 4, 6].into_iter(), &shards, true), 7);
    }
}
