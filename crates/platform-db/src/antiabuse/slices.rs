//! The scan in slices, so that it never keeps the game waiting.
//!
//! A pass goes through stages, and through each stage in batches of accounts or
//! alliances. A batch is one short transaction that also moves the stored place,
//! so whoever comes next goes on where the last one committed: after a restart,
//! on another worker, or after a week.

use std::time::{Duration, Instant};

use tokio_postgres::GenericClient;

use super::rules::RuleBook;
use super::scan::{Batch, Look, Span};
use super::{AntiabusePass, AntiabuseSlice};
use crate::{Database, StaffError};

/// No statement of a batch may take longer.
const STATEMENT_LIMIT: Duration = Duration::from_millis(1_000);
/// Batches grow below the first and shrink above the second.
const QUICK: Duration = Duration::from_millis(60);
const SLOW: Duration = Duration::from_millis(200);
const LARGEST_BATCH: i32 = 2_000;
const FIRST_BATCH: i32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Access,
    Transports,
    Trades,
    Treasuries,
    Battles,
    Detours,
    Automation,
    Hidden,
    Bans,
}

impl Stage {
    const ALL: [Self; 9] = [
        Self::Access,
        Self::Transports,
        Self::Trades,
        Self::Treasuries,
        Self::Battles,
        Self::Detours,
        Self::Automation,
        Self::Hidden,
        Self::Bans,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Access => "access",
            Self::Transports => "transports",
            Self::Trades => "trades",
            Self::Treasuries => "treasuries",
            Self::Battles => "battles",
            Self::Detours => "detours",
            Self::Automation => "automation",
            Self::Hidden => "hidden",
            Self::Bans => "bans",
        }
    }

    fn next(self) -> Option<Self> {
        let place = Self::ALL.iter().position(|stage| *stage == self)?;
        Self::ALL.get(place + 1).copied()
    }
}

impl Look<'_> {
    /// Advance the shard cursor once. Partition just these IDs before applying
    /// thresholds or querying evidence, keeping the global-only path cheap.
    async fn scan_worlds(
        &self,
        stage: Stage,
        batch: &mut Batch,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let ids = match stage {
            Stage::Transports => self.next_transports(batch).await?,
            Stage::Trades => self.next_trades(batch).await?,
            Stage::Treasuries => self.next_treasuries(batch).await?,
            _ => self.next_accounts(batch).await?,
        };
        if ids.is_empty() {
            return Ok(());
        }
        if self.book.scoped.is_empty() {
            return self.scan_ids(stage, ids, pass).await;
        }
        let sql = if matches!(stage, Stage::Treasuries) {
            "SELECT id,universe_id FROM alliances WHERE id=ANY($1) ORDER BY id"
        } else {
            "SELECT id,universe_id FROM users WHERE id=ANY($1) ORDER BY id"
        };
        let mut groups = std::collections::BTreeMap::<Option<i64>, Vec<i32>>::new();
        for row in self.transaction.query(sql, &[&ids]).await? {
            let world = row
                .get::<_, Option<i64>>(1)
                .filter(|id| self.book.scoped.contains_key(id));
            groups.entry(world).or_default().push(row.get(0));
        }
        for (world, ids) in groups {
            let rules = world.map_or(&self.book.global, |id| self.book.for_world(id));
            Look { rules, ..*self }.scan_ids(stage, ids, pass).await?;
        }
        Ok(())
    }

    async fn scan_ids(
        &self,
        stage: Stage,
        ids: Vec<i32>,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        match stage {
            Stage::Access => self.accesses(ids, pass).await,
            Stage::Transports => self.transports(ids, pass).await,
            Stage::Trades => self.trades(ids, pass).await,
            Stage::Treasuries => self.treasuries(ids, pass).await,
            Stage::Battles => self.battles(ids).await,
            Stage::Detours => self.detours(ids, pass).await,
            Stage::Automation => self.rhythms(ids, pass).await,
            Stage::Hidden => self.hidden(ids, pass).await,
            Stage::Bans => unreachable!("enforcement groups by account"),
        }
    }
}

enum Step {
    /// Another worker is at it.
    Taken,
    /// The last pass was a short time ago.
    Rested,
    Batch,
    PassDone {
        until: i64,
    },
}

/// Where the pass is, as stored.
struct Place {
    stage: Stage,
    span: Span,
    done_until: i32,
    size: i32,
}

/// Reads the place and keeps other workers away until the transaction ends.
/// Starts a pass if none is under way and the last one is `rest` ago.
async fn current_place(
    client: &impl GenericClient,
    rest: Duration,
) -> Result<Result<Place, Step>, StaffError> {
    // A shard that was never looked at starts a week ago.
    client
        .execute(
            "INSERT INTO antiabuse_scan_state (looked_at) VALUES (now() - INTERVAL '7 days')
             ON CONFLICT DO NOTHING",
            &[],
        )
        .await?;
    // A pass looks at a day at most. After a long stop, passes follow each other
    // until they have caught up; findings older than 180 days are deleted. What
    // was committed late is seen by the overlap, and nothing is found twice.
    let Some(row) = client
        .query_opt(
            "SELECT stage, done_until, batch,
                    (EXTRACT(EPOCH FROM pass_from) * 1000000)::BIGINT AS pass_from,
                    (EXTRACT(EPOCH FROM pass_until) * 1000000)::BIGINT AS pass_until,
                    (EXTRACT(EPOCH FROM last.at - INTERVAL '15 minutes') * 1000000)::BIGINT
                        AS next_from,
                    (EXTRACT(EPOCH FROM LEAST(now(), last.at + INTERVAL '1 day'))
                        * 1000000)::BIGINT AS next_until,
                    looked_at > now() - $1::DOUBLE PRECISION * INTERVAL '1 second' AS is_rested
             FROM antiabuse_scan_state
             CROSS JOIN LATERAL (
                SELECT GREATEST(looked_at, now() - INTERVAL '180 days') AS at
             ) AS last
             FOR UPDATE OF antiabuse_scan_state SKIP LOCKED",
            &[&rest.as_secs_f64()],
        )
        .await?
    else {
        return Ok(Err(Step::Taken));
    };
    if let Some(name) = row.get::<_, Option<String>>("stage") {
        let stage = Stage::ALL
            .into_iter()
            .find(|stage| stage.name() == name)
            .ok_or_else(|| StaffError::Database(format!("unknown anti-cheat stage {name}")))?;
        return Ok(Ok(Place {
            stage,
            span: Span {
                from: row.get("pass_from"),
                until: row.get("pass_until"),
            },
            done_until: row.get("done_until"),
            size: row.get("batch"),
        }));
    }
    if row.get("is_rested") {
        return Ok(Err(Step::Rested));
    }
    Ok(Ok(Place {
        stage: Stage::Access,
        span: Span {
            from: row.get("next_from"),
            until: row.get("next_until"),
        },
        done_until: 0,
        size: FIRST_BATCH,
    }))
}

/// `None` for a finished pass.
async fn store_place(
    client: &impl GenericClient,
    place: Option<&Place>,
    looked_at: Option<i64>,
) -> Result<(), StaffError> {
    client
        .execute(
            "UPDATE antiabuse_scan_state SET
                stage = $1,
                pass_from = 'epoch'::TIMESTAMPTZ + $2::BIGINT * INTERVAL '1 microsecond',
                pass_until = 'epoch'::TIMESTAMPTZ + $3::BIGINT * INTERVAL '1 microsecond',
                done_until = $4, batch = $5,
                looked_at = COALESCE(
                    'epoch'::TIMESTAMPTZ + $6::BIGINT * INTERVAL '1 microsecond', looked_at)",
            &[
                &place.map(|place| place.stage.name()),
                &place.map(|place| place.span.from),
                &place.map(|place| place.span.until),
                &place.map_or(0, |place| place.done_until),
                &place.map_or(FIRST_BATCH, |place| place.size),
                &looked_at,
            ],
        )
        .await?;
    Ok(())
}

impl Database {
    /// Goes on with the scan for about `budget`, or does nothing if the last pass
    /// is less than `rest` ago.
    pub async fn antiabuse_slice(
        &self,
        budget: Duration,
        rest: Duration,
    ) -> Result<AntiabuseSlice, StaffError> {
        let start = Instant::now();
        let rules = self.current_antiabuse_rules().await?;
        let mut slice = AntiabuseSlice::default();
        loop {
            match self.scan_step(&rules, rest, &mut slice.pass).await? {
                Step::Taken => {
                    slice.pass.skipped = true;
                    break;
                }
                Step::Rested => break,
                Step::Batch => {}
                Step::PassDone { .. } => slice.passes_done += 1,
            }
            if start.elapsed() >= budget {
                break;
            }
        }
        Ok(slice)
    }

    /// All that has happened until now, however long that takes. For tests and
    /// tools; the scheduler works in slices.
    pub async fn antiabuse_pass(&self) -> Result<AntiabusePass, StaffError> {
        let start: i64 = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT (EXTRACT(EPOCH FROM now()) * 1000000)::BIGINT AS at",
                &[],
            )
            .await?
            .get("at");
        let rules = self.current_antiabuse_rules().await?;
        let mut pass = AntiabusePass::default();
        loop {
            match self.scan_step(&rules, Duration::ZERO, &mut pass).await? {
                Step::Taken => {
                    pass.skipped = true;
                    return Ok(pass);
                }
                Step::PassDone { until } if until >= start => return Ok(pass),
                Step::PassDone { .. } | Step::Batch | Step::Rested => {}
            }
        }
    }

    async fn scan_step(
        &self,
        rules: &RuleBook,
        rest: Duration,
        pass: &mut AntiabusePass,
    ) -> Result<Step, StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // The game comes first: one processor, never for long, and no waiting for
        // the disk. If the database server crashes, the last batches are lost
        // together with the stored place, and are done again.
        transaction
            .batch_execute(&format!(
                "SET LOCAL statement_timeout = {}; SET LOCAL jit = off;
                 SET LOCAL max_parallel_workers_per_gather = 0;
                 SET LOCAL synchronous_commit = off",
                STATEMENT_LIMIT.as_millis()
            ))
            .await?;
        let mut place = match current_place(&*transaction, rest).await? {
            Ok(place) => place,
            Err(step) => return Ok(step),
        };
        let start = Instant::now();
        let mut batch = Batch {
            after: place.done_until,
            size: i64::from(place.size),
            last: None,
            is_full: false,
        };
        let mut found = AntiabusePass::default();
        let look = Look {
            transaction: &transaction,
            rules: &rules.global,
            book: rules,
            span: place.span,
        };
        let result = if matches!(place.stage, Stage::Bans) {
            self.enforce_rules(rules, &transaction, &mut batch, &mut found)
                .await
        } else {
            look.scan_worlds(place.stage, &mut batch, &mut found).await
        };
        let took = start.elapsed();
        if let Err(error) = result {
            transaction.rollback().await?;
            if took < STATEMENT_LIMIT {
                return Err(error);
            }
            if place.size > 1 {
                // Too much at once. The next try is smaller.
                place.size = (place.size / 8).max(1);
            } else if let Some(last) = batch.last {
                // One account must not stop the scan of all others.
                tracing::error!(
                    stage = place.stage.name(),
                    id = last,
                    %error,
                    "the anti-cheat scan leaves something out because it takes too long"
                );
                pass.left_out += 1;
                place.done_until = last;
            } else {
                return Err(error);
            }
            store_place(&**client, Some(&place), None).await?;
            return Ok(Step::Batch);
        }
        let step = match (batch.last.filter(|_| batch.is_full), place.stage.next()) {
            (Some(last), _) => {
                place.done_until = last;
                if took < QUICK {
                    place.size = (place.size * 2).min(LARGEST_BATCH);
                } else if took > SLOW {
                    place.size = (place.size / 2).max(1);
                }
                store_place(&*transaction, Some(&place), None).await?;
                Step::Batch
            }
            (None, Some(next)) => {
                place = Place {
                    stage: next,
                    done_until: 0,
                    size: FIRST_BATCH,
                    ..place
                };
                store_place(&*transaction, Some(&place), None).await?;
                Step::Batch
            }
            (None, None) => {
                store_place(&*transaction, None, Some(place.span.until)).await?;
                Step::PassDone {
                    until: place.span.until,
                }
            }
        };
        transaction.commit().await?;
        pass.findings += found.findings;
        pass.trials += found.trials;
        pass.bans += found.bans;
        pass.failed += found.failed;
        Ok(step)
    }
}
