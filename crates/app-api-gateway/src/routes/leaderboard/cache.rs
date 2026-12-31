//! Orders of rankings in the cache (RNK-006).
//!
//! For each ranking there is a sorted set, whose members are player or alliance
//! numbers with their rank, and the PostgreSQL snapshot it was read in. Nothing
//! in the cache is trusted: PostgreSQL decides whether the order is still current,
//! and supplies names and scores. Without the cache every page is calculated.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use game_leaderboard::MAX_PAGE_SIZE;
use platform_db::{
    wanted_ranking_page, CachedRanking, Database, DbResult, RankingOrder, RankingPage, RankingQuery,
};
use redis::aio::MultiplexedConnection;

/// An unused order goes away; a used one is checked each time.
const KEEP_SECONDS: i64 = 300;
/// Reading an order costs as much as a page, so it is not done for every change.
const REFILL_PAUSE: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_millis(250);
/// After a failure pages do not wait for the cache for this long.
const FAILURE_PAUSE: Duration = Duration::from_secs(5);
/// Members per command, so that the cache stays responsive for others.
const MEMBERS_AT_ONCE: usize = 1_000;

#[derive(Clone)]
pub(super) struct RankingCache {
    inner: Arc<Inner>,
}

struct Inner {
    client: redis::Client,
    connection: tokio::sync::Mutex<Option<MultiplexedConnection>>,
    failed_at: Mutex<Option<Instant>>,
    filled_at: Mutex<HashMap<String, Instant>>,
}

impl RankingCache {
    /// `None` without `CACHE_URL`. A wrong one is reported and not used.
    pub(super) fn from_environment() -> Option<&'static Self> {
        static CACHE: OnceLock<Option<RankingCache>> = OnceLock::new();
        CACHE
            .get_or_init(|| {
                let client = platform_tls::cache_url()
                    .transpose()?
                    .and_then(|url| platform_tls::redis_client(&url));
                match client {
                    Ok(client) => Some(RankingCache {
                        inner: Arc::new(Inner {
                            client,
                            connection: tokio::sync::Mutex::new(None),
                            failed_at: Mutex::new(None),
                            filled_at: Mutex::new(HashMap::new()),
                        }),
                    }),
                    Err(error) => {
                        tracing::error!(%error, "CACHE_URL is not valid; rankings are not cached");
                        None
                    }
                }
            })
            .as_ref()
    }

    /// The page from the cached order if that is current, and otherwise from
    /// PostgreSQL, which also renews the order.
    pub(super) async fn page(
        &self,
        database: &Database,
        shard_id: &str,
        query: &RankingQuery,
    ) -> DbResult<RankingPage> {
        let key = format!(
            "ranking:v1:{shard_id}:{}:{}:{}",
            query.universe_id,
            query.board.key(),
            query.category.key()
        );
        let own_id = match query.board {
            game_leaderboard::Board::Players => query.viewer,
            game_leaderboard::Board::Alliances => database.own_ranking_id(query).await?,
        };
        if let Some(cached) = self.read(&key, query, own_id).await {
            if let Some(page) = database.ranking_page_from_cache(query, &cached).await? {
                return Ok(page);
            }
        }
        let page = database.ranking_page(query).await?;
        if self.may_fill(&key) {
            let (cache, database, query) = (self.clone(), database.clone(), *query);
            tokio::spawn(async move {
                match database
                    .ranking_order(query.universe_id, query.board, query.category)
                    .await
                {
                    Ok(order) => cache.write(&key, &order).await,
                    Err(error) => tracing::warn!(%error, "ranking order was not read"),
                }
            });
        }
        Ok(page)
    }

    async fn read(
        &self,
        key: &str,
        query: &RankingQuery,
        own_id: Option<i32>,
    ) -> Option<CachedRanking> {
        let snapshot_key = snapshot_key(key);
        let mut first = redis::pipe();
        first.atomic().get(&snapshot_key).zcard(key);
        // Nobody has the number 0.
        first.zscore(key, own_id.unwrap_or(0));
        let size = query.page_size.clamp(1, MAX_PAGE_SIZE) as isize;
        // A numbered page (including the default first page) and a viewer
        // with no ranking identity have a known offset before the first read.
        // Fetch their whole page in the same Redis transaction.
        if query.page.is_some() || own_id.is_none() {
            let page = wanted_ranking_page(query, None);
            let start = (page as isize - 1) * size;
            first.zrange(key, start, start + size - 1);
            let (snapshot, total, own_rank, ids): (Option<String>, i64, Option<i64>, Vec<i32>) =
                self.ask(&first).await?;
            return Some(CachedRanking {
                snapshot: snapshot?,
                total,
                own_rank: own_id.and(own_rank),
                page,
                ids,
            });
        }
        // For page=own the first result determines the range of the second.
        let (snapshot, total, own_rank): (Option<String>, i64, Option<i64>) =
            self.ask(&first).await?;
        let snapshot = snapshot?;
        let page = wanted_ranking_page(query, own_rank);
        let start = (page as isize - 1) * size;
        let mut second = redis::pipe();
        second
            .atomic()
            .get(&snapshot_key)
            .zrange(key, start, start + size - 1);
        let (again, ids): (Option<String>, Vec<i32>) = self.ask(&second).await?;
        // Replaced in between: the two halves do not belong together.
        (again.as_ref() == Some(&snapshot)).then_some(CachedRanking {
            snapshot,
            total,
            own_rank,
            page,
            ids,
        })
    }

    async fn write(&self, key: &str, order: &RankingOrder) {
        let snapshot_key = snapshot_key(key);
        let mut pipe = redis::pipe();
        pipe.atomic().del(key).ignore();
        for (chunk, ids) in order.ids.chunks(MEMBERS_AT_ONCE).enumerate() {
            let ranked: Vec<(i64, i32)> = ids
                .iter()
                .enumerate()
                .map(|(place, id)| ((chunk * MEMBERS_AT_ONCE + place + 1) as i64, *id))
                .collect();
            pipe.zadd_multiple(key, &ranked).ignore();
        }
        pipe.set_ex(&snapshot_key, &order.snapshot, KEEP_SECONDS as u64)
            .ignore()
            .expire(key, KEEP_SECONDS)
            .ignore();
        let _: Option<()> = self.ask(&pipe).await;
    }

    fn may_fill(&self, key: &str) -> bool {
        if self.is_paused() {
            return false;
        }
        let mut filled = self.inner.filled_at.lock().expect("ranking cache poisoned");
        if filled
            .get(key)
            .is_some_and(|last| last.elapsed() < REFILL_PAUSE)
        {
            return false;
        }
        filled.insert(key.to_string(), Instant::now());
        true
    }

    fn is_paused(&self) -> bool {
        self.inner
            .failed_at
            .lock()
            .expect("ranking cache poisoned")
            .is_some_and(|failed| failed.elapsed() < FAILURE_PAUSE)
    }

    /// `None` if the cache does not answer in time. That costs only speed.
    async fn ask<T: redis::FromRedisValue>(&self, pipe: &redis::Pipeline) -> Option<T> {
        if self.is_paused() {
            return None;
        }
        let answer = tokio::time::timeout(TIMEOUT, async {
            let connection = {
                let mut open = self.inner.connection.lock().await;
                match &*open {
                    Some(connection) => connection.clone(),
                    None => {
                        let new = self.inner.client.get_multiplexed_async_connection().await?;
                        open.insert(new).clone()
                    }
                }
            };
            let mut connection = connection;
            pipe.query_async(&mut connection).await
        })
        .await;
        let reason = match answer {
            Ok(Ok(value)) => return Some(value),
            Ok(Err(error)) => error.to_string(),
            Err(_) => "no answer in time".to_string(),
        };
        tracing::warn!(%reason, "ranking cache is not available; PostgreSQL answers");
        *self.inner.failed_at.lock().expect("ranking cache poisoned") = Some(Instant::now());
        *self.inner.connection.lock().await = None;
        None
    }
}

fn snapshot_key(key: &str) -> String {
    format!("{key}:snapshot")
}
