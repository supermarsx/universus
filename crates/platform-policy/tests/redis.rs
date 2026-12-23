//! One count for several instances, and what is left of it without Redis.

use std::time::{Duration, Instant};

use platform_policy::{Limit, RateLimiter, Receipt, Spending, Taken};
use platform_testkit::TestRedis;

const FOUR: Limit = Limit {
    calls: 4,
    seconds: 60,
};

fn instance(redis: &TestRedis) -> RateLimiter {
    RateLimiter::with_redis(redis.url()).unwrap()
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
    let redis = TestRedis::start();
    let (one, other) = (instance(&redis), instance(&redis));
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
    let redis = TestRedis::start();
    let instances = [instance(&redis), instance(&redis)];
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
    let redis = TestRedis::start();
    let (one, other) = (instance(&redis), instance(&redis));
    for _ in 0..3 {
        let _counted = passes(&one, "a").await.unwrap();
    }
    redis.pause();
    let started = Instant::now();
    let _fourth = passes(&one, "a").await.expect("the count goes on");
    assert!(passes(&one, "a").await.is_none(), "it began anew");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "waited {:?}",
        started.elapsed()
    );
    // Without Redis, every instance has a limit of its own.
    for _ in 0..4 {
        let _counted = passes(&other, "a").await.unwrap();
    }
    assert!(passes(&other, "a").await.is_none());

    redis.resume();
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    // The counts of this process still hold, and Redis has its own three.
    assert!(passes(&one, "a").await.is_none());
    let third = instance(&redis);
    // Redis may still carry out the fourth, which it got before it stopped.
    let _maybe = passes(&third, "a").await;
    assert!(passes(&third, "a").await.is_none());
}

#[tokio::test]
async fn instances_share_the_amounts_too() {
    let redis = TestRedis::start();
    let (one, other) = (instance(&redis), instance(&redis));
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
