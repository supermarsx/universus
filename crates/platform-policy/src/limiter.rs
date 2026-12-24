//! Counts calls in a sliding window, in the cache (which speaks the protocol of
//! Redis) and in this process.
//!
//! Both must agree. While it answers, every instance shares one count. When
//! it does not, each instance goes on with its own count, which already holds
//! what it let through before: a limit never disappears, it only becomes one
//! per instance (SEC-010).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use redis::aio::MultiplexedConnection;
use redis::Script;

const PREFIX: &str = "universus:limit:";
const REDIS_TIMEOUT: Duration = Duration::from_millis(250);
/// After a failure Redis is left alone for this long, so that an outage does
/// not slow every request down.
const REDIS_PAUSE: Duration = Duration::from_secs(1);
const SAY_FULL_AGAIN: Duration = Duration::from_secs(60);
const SWEEP_ABOVE: usize = 10_000;

/// Times come from Redis, so the clocks of the instances do not matter.
///
/// The new entry has to be the first write: a script that has written before, even if
/// only to remove nothing, is not held to `maxmemory`. A full cache thus still knows
/// every count, but takes no entry, and the call is counted in this process.
const TAKE: &str = r"
local time = redis.call('TIME')
local now = time[1] * 1000 + math.floor(time[2] / 1000)
local window = tonumber(ARGV[1])
local limit = tonumber(ARGV[2])
local used = redis.call('ZCOUNT', KEYS[1], '(' .. (now - window), '+inf')
if used >= limit then
    local entry = redis.call('ZRANGE', KEYS[1], -limit, -limit, 'WITHSCORES')
    return {0, (entry[2] or now) + window - now}
end
if ARGV[3] ~= '' then
    redis.call('ZADD', KEYS[1], now, ARGV[3])
    redis.call('ZREMRANGEBYSCORE', KEYS[1], '-inf', now - window)
    redis.call('PEXPIRE', KEYS[1], window)
end
return {1, 0}
";

/// The same for amounts. A member begins with its amount.
const SPEND: &str = r"
local time = redis.call('TIME')
local now = time[1] * 1000 + math.floor(time[2] / 1000)
local window = tonumber(ARGV[1])
local entries = redis.call('ZRANGEBYSCORE', KEYS[1], '(' .. (now - window), '+inf', 'WITHSCORES')
local over = tonumber(ARGV[3]) - tonumber(ARGV[2])
for i = 1, #entries, 2 do
    over = over + tonumber(string.match(entries[i], '^%d+'))
end
if over > 0 then
    for i = 1, #entries, 2 do
        over = over - tonumber(string.match(entries[i], '^%d+'))
        if over <= 0 then
            return {0, entries[i + 1] + window - now}
        end
    end
    return {0, window}
end
if ARGV[4] ~= '' then
    redis.call('ZADD', KEYS[1], now, ARGV[4])
    redis.call('ZREMRANGEBYSCORE', KEYS[1], '-inf', now - window)
    redis.call('PEXPIRE', KEYS[1], window)
end
return {1, 0}
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub calls: u32,
    pub seconds: u32,
}

/// An amount to count against the most that is allowed in a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spending {
    pub key: String,
    pub amount: u64,
    pub most: u64,
    pub seconds: u32,
}

/// A counted call. Give it back if it turns out that it should not count.
#[derive(Debug)]
#[must_use]
pub struct Receipt {
    key: String,
    id: String,
}

#[derive(Debug)]
pub enum Taken {
    Granted(Receipt),
    /// How many seconds until the next call can pass, at least 1.
    Refused {
        retry_after: u64,
    },
}

#[derive(Clone)]
pub struct RateLimiter {
    redis: Option<Arc<RedisCounter>>,
    local: Arc<Mutex<LocalCounter>>,
    instance: Arc<str>,
    next: Arc<AtomicU64>,
}

struct RedisCounter {
    client: redis::Client,
    take: Script,
    spend: Script,
    link: tokio::sync::Mutex<Link>,
    /// How long a request waits for it, to connect and to answer.
    patience: Duration,
}

#[derive(Default)]
struct Link {
    connection: Option<MultiplexedConnection>,
    paused_until: Option<Instant>,
    said_full: Option<Instant>,
}

#[derive(Default)]
struct LocalCounter {
    calls: HashMap<String, LocalCalls>,
    sweep_at: usize,
}

struct LocalCalls {
    window: Duration,
    /// Oldest first, each with what it counts for.
    entries: VecDeque<(Instant, String, u64)>,
    used: u64,
}

impl RateLimiter {
    /// Counts in this process only.
    pub fn local() -> Self {
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        // Unique among instances and among limiters of one process.
        static MADE: AtomicU64 = AtomicU64::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        Self {
            redis: None,
            local: Arc::default(),
            instance: format!("{:x}-{started:x}-{made:x}", std::process::id()).into(),
            next: Arc::default(),
        }
    }

    pub fn with_redis(url: &str) -> Result<Self, String> {
        Self::with_patience(url, REDIS_TIMEOUT)
    }

    /// For tests of the shared count: on a busy machine the way to a container can take
    /// longer than a request may wait, and then every instance counts for itself.
    #[doc(hidden)]
    pub fn with_patience(url: &str, patience: Duration) -> Result<Self, String> {
        let client =
            platform_tls::redis_client(url).map_err(|error| format!("CACHE_URL: {error}"))?;
        Ok(Self {
            redis: Some(Arc::new(RedisCounter {
                client,
                take: Script::new(TAKE),
                spend: Script::new(SPEND),
                link: tokio::sync::Mutex::default(),
                patience,
            })),
            ..Self::local()
        })
    }

    /// From `CACHE_URL`. A URL that cannot be used is an error at start, not a
    /// silent change to counting per instance.
    pub fn from_env() -> Result<Self, String> {
        match platform_tls::cache_url()? {
            Some(url) => Self::with_redis(&url),
            None => {
                tracing::warn!("CACHE_URL is not set: rate limits count in this process only");
                Ok(Self::local())
            }
        }
    }

    pub fn shares_counts(&self) -> bool {
        self.redis.is_some()
    }

    /// Whether the counts are shared at the moment, as far as they should be.
    pub async fn answers(&self) -> Result<(), String> {
        let Some(redis) = &self.redis else {
            return Ok(());
        };
        redis
            .run(
                |mut link| async move { redis::cmd("PING").query_async::<String>(&mut link).await },
            )
            .await
            .map(|_| ())
            .ok_or_else(|| "the cache does not answer".to_string())
    }

    /// Counts a call before it runs, so that simultaneous ones cannot exceed
    /// the limit together.
    pub async fn take(&self, key: &str, limit: Limit) -> Taken {
        let id = format!(
            "{}-{}",
            self.instance,
            self.next.fetch_add(1, Ordering::Relaxed)
        );
        if let Err(retry_after) = self.locally().take(key, limit.into(), Some((&id, 1))) {
            return Taken::Refused { retry_after };
        }
        if let Some(Err(retry_after)) = self.ask_redis(key, limit, &id).await {
            self.locally().give_back(key, &id);
            return Taken::Refused { retry_after };
        }
        Taken::Granted(Receipt {
            key: key.to_string(),
            id,
        })
    }

    /// Takes one of each, or none.
    pub async fn take_all(&self, wanted: &[(String, Limit)]) -> Result<Vec<Receipt>, u64> {
        let mut receipts = Vec::with_capacity(wanted.len());
        for (key, limit) in wanted {
            match self.take(key, *limit).await {
                Taken::Granted(receipt) => receipts.push(receipt),
                Taken::Refused { retry_after } => {
                    self.give_back(receipts).await;
                    return Err(retry_after);
                }
            }
        }
        Ok(receipts)
    }

    /// What [`take_all`](Self::take_all) would answer, without counting.
    pub async fn would_refuse(&self, wanted: &[(String, Limit)]) -> Option<u64> {
        for (key, limit) in wanted {
            if let Err(retry_after) = self.locally().take(key, (*limit).into(), None) {
                return Some(retry_after);
            }
            if let Some(Err(retry_after)) = self.ask_redis(key, *limit, "").await {
                return Some(retry_after);
            }
        }
        None
    }

    /// Counts an amount. More than `most` at once never passes.
    pub async fn spend(&self, spending: &Spending) -> Taken {
        let Spending { key, amount, .. } = spending;
        let id = format!(
            "{amount}:{}-{}",
            self.instance,
            self.next.fetch_add(1, Ordering::Relaxed)
        );
        if let Err(retry_after) = self
            .locally()
            .take(key, spending.into(), Some((&id, *amount)))
        {
            return Taken::Refused { retry_after };
        }
        if let Some(Err(retry_after)) = self.ask_redis_to_spend(spending, &id).await {
            self.locally().give_back(key, &id);
            return Taken::Refused { retry_after };
        }
        Taken::Granted(Receipt {
            key: key.clone(),
            id,
        })
    }

    /// What [`spend`](Self::spend) would answer, without counting.
    pub async fn would_refuse_to_spend(&self, spending: &Spending) -> Option<u64> {
        let locally = self.locally().take(&spending.key, spending.into(), None);
        if let Err(retry_after) = locally {
            return Some(retry_after);
        }
        self.ask_redis_to_spend(spending, "").await?.err()
    }

    pub async fn give_back(&self, receipts: impl IntoIterator<Item = Receipt>) {
        for Receipt { key, id } in receipts {
            self.locally().give_back(&key, &id);
            if let Some(redis) = &self.redis {
                let mut command = redis::cmd("ZREM");
                command.arg(format!("{PREFIX}{key}")).arg(&id);
                redis
                    .run(|mut link| async move { command.query_async::<i64>(&mut link).await })
                    .await;
            }
        }
    }

    fn locally(&self) -> std::sync::MutexGuard<'_, LocalCounter> {
        self.local.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None` if Redis is not used or does not answer.
    async fn ask_redis(&self, key: &str, limit: Limit, id: &str) -> Option<Result<(), u64>> {
        let redis = self.redis.as_ref()?;
        let mut call = redis.take.key(format!("{PREFIX}{key}"));
        call.arg(u64::from(limit.seconds) * 1_000)
            .arg(limit.calls)
            .arg(id);
        let (granted, wait): (i64, i64) = redis
            .run(|mut link| async move { call.invoke_async(&mut link).await })
            .await?;
        Some(told(granted, wait))
    }

    async fn ask_redis_to_spend(&self, spending: &Spending, id: &str) -> Option<Result<(), u64>> {
        let redis = self.redis.as_ref()?;
        let mut call = redis.spend.key(format!("{PREFIX}{}", spending.key));
        call.arg(u64::from(spending.seconds) * 1_000)
            .arg(spending.most)
            .arg(spending.amount)
            .arg(id);
        let (granted, wait): (i64, i64) = redis
            .run(|mut link| async move { call.invoke_async(&mut link).await })
            .await?;
        Some(told(granted, wait))
    }
}

/// The answer of a script.
fn told(granted: i64, wait: i64) -> Result<(), u64> {
    if granted == 1 {
        Ok(())
    } else {
        Err(u64::try_from(wait).unwrap_or(0).div_ceil(1_000).max(1))
    }
}

/// What the count in this process needs to know.
#[derive(Clone, Copy)]
struct Room {
    amount: u64,
    most: u64,
    window: Duration,
}

impl From<Limit> for Room {
    fn from(limit: Limit) -> Self {
        Self {
            amount: 1,
            most: limit.calls.into(),
            window: Duration::from_secs(limit.seconds.into()),
        }
    }
}

impl From<&Spending> for Room {
    fn from(spending: &Spending) -> Self {
        Self {
            amount: spending.amount,
            most: spending.most,
            window: Duration::from_secs(spending.seconds.into()),
        }
    }
}

impl RedisCounter {
    async fn run<T, F, R>(&self, work: F) -> Option<T>
    where
        F: FnOnce(MultiplexedConnection) -> R,
        R: std::future::Future<Output = redis::RedisResult<T>>,
    {
        let link = tokio::time::timeout(self.patience, self.connection())
            .await
            .unwrap_or_else(|_| Err("no connection in time".to_string()));
        let outcome = match link {
            Ok(None) => return None,
            Ok(Some(link)) => tokio::time::timeout(self.patience, work(link))
                .await
                .map_err(|_| "no answer in time".to_string())
                .and_then(|answer| match answer {
                    // It is full, but it answers, and still knows the counts it has.
                    Err(error) if error.code() == Some("OOM") => Ok(None),
                    Err(error) => Err(error.to_string()),
                    Ok(value) => Ok(Some(value)),
                }),
            Err(error) => Err(error),
        };
        match outcome {
            Ok(Some(value)) => Some(value),
            Ok(None) => {
                let mut link = self.link.lock().await;
                let now = Instant::now();
                if link
                    .said_full
                    .is_none_or(|said| now - said > SAY_FULL_AGAIN)
                {
                    link.said_full = Some(now);
                    tracing::warn!("the cache is full: new calls count per instance");
                }
                None
            }
            Err(error) => {
                let mut link = self.link.lock().await;
                link.connection = None;
                link.paused_until = Some(Instant::now() + REDIS_PAUSE);
                drop(link);
                tracing::warn!(%error, "the cache does not answer: rate limits count per instance");
                None
            }
        }
    }

    /// `Ok(None)` shortly after a failure.
    async fn connection(&self) -> Result<Option<MultiplexedConnection>, String> {
        let mut link = self.link.lock().await;
        if link
            .paused_until
            .is_some_and(|until| Instant::now() < until)
        {
            return Ok(None);
        }
        if link.connection.is_none() {
            // Until this succeeds, others go on without Redis.
            link.paused_until = Some(Instant::now() + REDIS_PAUSE);
            let connection = self
                .client
                .get_multiplexed_async_connection()
                .await
                .map_err(|error| error.to_string())?;
            link.connection = Some(connection);
            link.paused_until = None;
        }
        Ok(link.connection.clone())
    }
}

impl LocalCounter {
    fn take(&mut self, key: &str, room: Room, id: Option<(&str, u64)>) -> Result<(), u64> {
        let now = Instant::now();
        let Room {
            amount,
            most,
            window,
        } = room;
        if self.calls.len() > self.sweep_at.max(SWEEP_ABOVE) {
            self.calls.retain(|_, calls| {
                calls.forget_old(now);
                !calls.entries.is_empty()
            });
            self.sweep_at = self.calls.len() * 2;
        }
        let mut over = i128::from(amount) - i128::from(most);
        if let Some(calls) = self.calls.get_mut(key) {
            calls.window = window;
            calls.forget_old(now);
            over += i128::from(calls.used);
        }
        if over > 0 {
            // Until enough of the oldest entries are forgotten.
            let entries = self.calls.get(key).map(|calls| calls.entries.iter());
            let wait = entries
                .into_iter()
                .flatten()
                .find(|(_, _, counted)| {
                    over -= i128::from(*counted);
                    over <= 0
                })
                .map_or(window, |(taken, ..)| (*taken + window).duration_since(now));
            return Err(wait.as_millis().div_ceil(1_000).max(1) as u64);
        }
        if let Some((id, counted)) = id {
            let calls = self
                .calls
                .entry(key.to_string())
                .or_insert_with(|| LocalCalls {
                    window,
                    entries: VecDeque::new(),
                    used: 0,
                });
            calls.entries.push_back((now, id.to_string(), counted));
            calls.used += counted;
        }
        Ok(())
    }

    fn give_back(&mut self, key: &str, id: &str) {
        if let Some(calls) = self.calls.get_mut(key) {
            let used = &mut calls.used;
            calls.entries.retain(|(_, taken, counted)| {
                if taken == id {
                    *used -= counted;
                }
                taken != id
            });
        }
    }
}

impl LocalCalls {
    fn forget_old(&mut self, now: Instant) {
        while let Some((taken, _, counted)) = self.entries.front() {
            if now.duration_since(*taken) < self.window {
                break;
            }
            self.used -= counted;
            self.entries.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: Limit = Limit {
        calls: 2,
        seconds: 1,
    };

    fn granted(taken: Taken) -> Receipt {
        match taken {
            Taken::Granted(receipt) => receipt,
            Taken::Refused { retry_after } => panic!("refused for {retry_after} s"),
        }
    }

    #[tokio::test]
    async fn counts_give_back_and_forget() {
        let limiter = RateLimiter::local();
        let _first = granted(limiter.take("a", TWO).await);
        let second = granted(limiter.take("a", TWO).await);
        assert!(matches!(
            limiter.take("a", TWO).await,
            Taken::Refused { retry_after: 1 }
        ));
        assert!(matches!(limiter.take("b", TWO).await, Taken::Granted(_)));
        limiter.give_back([second]).await;
        let wanted = [("a".to_string(), TWO)];
        assert_eq!(limiter.would_refuse(&wanted).await, None);
        assert_eq!(limiter.would_refuse(&wanted).await, None);
        let _again = granted(limiter.take("a", TWO).await);
        assert_eq!(limiter.would_refuse(&wanted).await, Some(1));
        tokio::time::sleep(Duration::from_millis(1_050)).await;
        assert!(matches!(limiter.take("a", TWO).await, Taken::Granted(_)));
    }

    #[tokio::test]
    async fn amounts_count_together() {
        let limiter = RateLimiter::local();
        let of = |amount| Spending {
            key: "a".to_string(),
            amount,
            most: 100,
            seconds: 1,
        };
        assert_eq!(limiter.would_refuse_to_spend(&of(101)).await, Some(1));
        let first = granted(limiter.spend(&of(60)).await);
        assert_eq!(limiter.would_refuse_to_spend(&of(40)).await, None);
        assert_eq!(limiter.would_refuse_to_spend(&of(41)).await, Some(1));
        assert!(matches!(
            limiter.spend(&of(41)).await,
            Taken::Refused { retry_after: 1 }
        ));
        let _rest = granted(limiter.spend(&of(40)).await);
        limiter.give_back([first]).await;
        assert_eq!(limiter.would_refuse_to_spend(&of(60)).await, None);
        assert_eq!(limiter.would_refuse_to_spend(&of(61)).await, Some(1));
        tokio::time::sleep(Duration::from_millis(1_050)).await;
        assert_eq!(limiter.would_refuse_to_spend(&of(100)).await, None);
    }

    #[tokio::test]
    async fn a_refused_part_takes_nothing() {
        let limiter = RateLimiter::local();
        let one = Limit { calls: 1, ..TWO };
        let wanted = [("wide".to_string(), one), ("narrow".to_string(), one)];
        let _taken = granted(limiter.take("narrow", one).await);
        assert_eq!(limiter.take_all(&wanted).await.unwrap_err(), 1);
        assert_eq!(limiter.would_refuse(&wanted[..1]).await, None);
    }

    #[tokio::test]
    async fn simultaneous_calls_never_exceed_the_limit() {
        let limiter = RateLimiter::local();
        let limit = Limit {
            calls: 7,
            seconds: 60,
        };
        let calls: Vec<_> = (0..50)
            .map(|_| {
                let limiter = limiter.clone();
                tokio::spawn(
                    async move { matches!(limiter.take("a", limit).await, Taken::Granted(_)) },
                )
            })
            .collect();
        let mut passed = 0;
        for call in calls {
            passed += usize::from(call.await.unwrap());
        }
        assert_eq!(passed, 7);
    }

    /// Nothing listens on this port.
    #[tokio::test]
    async fn without_redis_the_limit_holds_in_this_process() {
        let limiter = RateLimiter::with_redis("redis://127.0.0.1:1").unwrap();
        let limit = Limit {
            calls: 2,
            seconds: 60,
        };
        let _one = granted(limiter.take("a", limit).await);
        let _two = granted(limiter.take("a", limit).await);
        assert!(matches!(
            limiter.take("a", limit).await,
            Taken::Refused { .. }
        ));
    }

    #[test]
    fn the_password_in_a_bad_url_is_not_repeated() {
        let error = RateLimiter::with_redis("http://user:hunter2@host").err();
        assert!(!error.unwrap().contains("hunter2"));
    }
}
