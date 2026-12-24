//! One count for several instances, and what is left of it without Redis.

use std::time::{Duration, Instant};

use platform_policy::{Limit, RateLimiter, Receipt, Spending, Taken};
use platform_testkit::TestCache;

const FOUR: Limit = Limit {
    calls: 4,
    seconds: 60,
};

fn instance(cache: &TestCache) -> RateLimiter {
    // The limiter says when it goes on without the cache, which explains a wrong count.
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    // These tests are about counting. How long a request waits is tested with an outage.
    RateLimiter::with_patience(cache.url(), Duration::from_secs(5)).unwrap()
}

async fn passes(limiter: &RateLimiter, key: &str) -> Option<Receipt> {
    match limiter.take(key, FOUR).await {
        Taken::Granted(receipt) => Some(receipt),
        Taken::Refused { retry_after } => {
            assert!((1..=60).contains(&retry_after), "{retry_after}");
            None
        }
    }
}

#[tokio::test]
async fn instances_share_one_count() {
    let cache = TestCache::start();
    let (one, other) = (instance(&cache), instance(&cache));
    let mut receipts = Vec::new();
    for limiter in [&one, &other, &one, &other] {
        receipts.push(passes(limiter, "a").await.expect("within the limit"));
    }
    assert!(passes(&one, "a").await.is_none());
    assert!(passes(&other, "a").await.is_none());
    // Somebody else has a count of their own.
    assert!(passes(&other, "b").await.is_some());

    // One given back can be taken anywhere, once.
    one.give_back([receipts.remove(0)]).await;
    let wanted = [("a".to_string(), FOUR)];
    assert_eq!(other.would_refuse(&wanted).await, None);
    assert!(passes(&other, "a").await.is_some());
    assert!(passes(&one, "a").await.is_none());
    assert!(other.would_refuse(&wanted).await.is_some());
}

#[tokio::test]
async fn many_at_once_on_two_instances_do_not_exceed_the_limit() {
    let cache = TestCache::start();
    let instances = [instance(&cache), instance(&cache)];
    let calls: Vec<_> = (0..40)
        .map(|index| {
            let limiter = instances[index % 2].clone();
            tokio::spawn(async move { limiter.take("a", FOUR).await })
        })
        .collect();
    let mut passed = 0;
    for call in calls {
        passed += usize::from(matches!(call.await.unwrap(), Taken::Granted(_)));
    }
    assert_eq!(passed, 4);
}

#[tokio::test]
async fn an_outage_neither_lifts_the_limit_nor_stops_the_game() {
    let cache = TestCache::start();
    let one = RateLimiter::with_patience(cache.url(), Duration::from_secs(1)).unwrap();
    // As in the game.
    let other = RateLimiter::with_redis(cache.url()).unwrap();
    for _ in 0..3 {
        let _counted = passes(&one, "a").await.unwrap();
    }
    cache.pause();
    let started = Instant::now();
    let _fourth = passes(&one, "a").await.expect("the count goes on");
    assert!(passes(&one, "a").await.is_none(), "it began anew");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "waited {:?}",
        started.elapsed()
    );
    // Without Redis, every instance has a limit of its own.
    let started = Instant::now();
    for _ in 0..4 {
        let _counted = passes(&other, "a").await.unwrap();
    }
    assert!(passes(&other, "a").await.is_none());
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{other_waited:?}",
        other_waited = started.elapsed()
    );

    cache.resume();
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    // The counts of this process still hold, and Redis has its own three.
    assert!(passes(&one, "a").await.is_none());
    let third = instance(&cache);
    // Redis may still carry out the fourth, which it got before it stopped.
    let _maybe = passes(&third, "a").await;
    assert!(passes(&third, "a").await.is_none());
}

/// A full cache refuses new entries. It forgets no count, and what it cannot count is
/// counted here.
#[tokio::test]
async fn a_full_cache_lifts_no_limit() {
    let cache = TestCache::start();
    let (one, other) = (instance(&cache), instance(&cache));
    for _ in 0..4 {
        let _counted = passes(&one, "a").await.unwrap();
    }
    let _counted = passes(&one, "b").await.unwrap();
    // Beyond `maxmemory` in valkey.conf. In many scripts, because the server looks at
    // its memory only before each one.
    let fill = "local name = 'fill:' .. redis.call('DBSIZE')
        return redis.pcall('SET', name, string.rep('x', 4000000)).err or 'there was room'";
    let answers = cache.cli(&["-r", "120", "EVAL", fill, "0"]).unwrap();
    let last = answers.lines().last().unwrap_or_default();
    assert!(last.starts_with("OOM"), "{last}");
    // It is just at its limit now, and some buffer that is freed would make room for the
    // small entries of the limiter. So that it stays full:
    cache.cli(&["CONFIG", "SET", "maxmemory", "300mb"]).unwrap();
    let counted_there = || cache.cli(&["ZCARD", "universus:limit:b"]).unwrap();
    assert_eq!(counted_there(), "1");

    // The full count is known to everybody still.
    assert!(passes(&other, "a").await.is_none());
    let started = Instant::now();
    // One more instance does not know of the call for "b", and has a limit of its own.
    for limiter in [&one, &other] {
        let mut passed = 0;
        for _ in 0..12 {
            passed += usize::from(passes(limiter, "b").await.is_some());
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        assert!((3..=4).contains(&passed), "{passed}");
        assert!(passes(limiter, "a").await.is_none(), "a limit was lifted");
    }
    assert!(
        started.elapsed() < Duration::from_secs(12),
        "it holds calls up"
    );
    assert_eq!(counted_there(), "1", "the cache was not full");

    cache
        .cli(&[
            "EVAL",
            "for _, key in ipairs(redis.call('KEYS', 'fill:*')) do redis.call('DEL', key) end",
            "0",
        ])
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert!(passes(&instance(&cache), "a").await.is_none(), "forgotten");
}

#[tokio::test]
async fn instances_share_the_amounts_too() {
    let cache = TestCache::start();
    let (one, other) = (instance(&cache), instance(&cache));
    let of = |amount| Spending {
        key: "ships".to_string(),
        amount,
        most: 100,
        seconds: 60,
    };
    let Taken::Granted(first) = one.spend(&of(70)).await else {
        panic!("within the limit");
    };
    assert!(other.would_refuse_to_spend(&of(31)).await.is_some());
    assert!(matches!(
        other.spend(&of(31)).await,
        Taken::Refused {
            retry_after: 1..=60
        }
    ));
    assert!(matches!(other.spend(&of(30)).await, Taken::Granted(_)));
    assert!(one.would_refuse_to_spend(&of(1)).await.is_some());
    one.give_back([first]).await;
    assert_eq!(one.would_refuse_to_spend(&of(70)).await, None);
    assert!(one.would_refuse_to_spend(&of(71)).await.is_some());
}
