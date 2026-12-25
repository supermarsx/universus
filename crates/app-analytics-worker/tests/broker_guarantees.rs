//! What the game relies on in the message broker, against the real one (ANA-001).
//! Whoever changes the product or its version has to pass these.

#[path = "support/broker.rs"]
mod broker;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use broker::{declare, docker, try_connect_to, unique, TestBroker, Wishes, USER};
use futures_util::StreamExt;
use lapin::options::{
    BasicAckOptions, BasicConsumeOptions, BasicPublishOptions, BasicQosOptions, BasicRejectOptions,
    ConfirmSelectOptions,
};
use lapin::types::FieldTable;
use lapin::{BasicProperties, Channel, Confirmation};

const QUEUE: &str = "guarantees";

/// Whether the broker confirmed a persistent message, as the gateway asks for it.
async fn confirmed(channel: &Channel, queue: &str, body: &[u8]) -> Result<bool, String> {
    let options = BasicPublishOptions {
        mandatory: true,
        ..BasicPublishOptions::default()
    };
    let properties = BasicProperties::default().with_delivery_mode(2);
    let sent = async {
        channel
            .basic_publish("".into(), queue.into(), options, body, properties)
            .await
            .map_err(|error| error.to_string())?
            .await
            .map_err(|error| error.to_string())
    };
    match tokio::time::timeout(Duration::from_secs(10), sent).await {
        Err(_) => Err("no confirmation in time".to_string()),
        Ok(Err(error)) => Err(error),
        Ok(Ok(Confirmation::Ack(None))) => Ok(true),
        Ok(Ok(Confirmation::Ack(Some(_)) | Confirmation::Nack(_))) => Ok(false),
        Ok(Ok(Confirmation::NotRequested)) => panic!("the channel confirms nothing"),
    }
}

async fn confirming(broker: &TestBroker) -> (lapin::Connection, Channel) {
    let (connection, channel) = broker.channel().await;
    declare(&channel, QUEUE).await;
    channel
        .confirm_select(ConfirmSelectOptions::default())
        .await
        .unwrap();
    (connection, channel)
}

/// Takes and acknowledges everything that waits.
async fn take_all(broker: &TestBroker) -> Vec<Vec<u8>> {
    let (connection, channel) = broker.channel().await;
    let mut taken = Vec::new();
    while let Some(message) = channel
        .basic_get(QUEUE.into(), Default::default())
        .await
        .unwrap()
    {
        taken.push(message.data.clone());
        message.ack(BasicAckOptions::default()).await.unwrap();
    }
    connection.close(200, "".into()).await.unwrap();
    taken
}

struct Volume(String);

impl Drop for Volume {
    fn drop(&mut self) {
        for _ in 0..50 {
            if docker(&["volume", "rm", &self.0]).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// `docker kill` in the middle of publishing, five times, on one volume.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_was_confirmed_survives_docker_kill() {
    let volume = Volume(unique("universus-testbroker-data"));
    let wishes = || Wishes {
        volume: Some(&volume.0),
        password: Some("the-same"),
        ..Wishes::default()
    };
    let mut promised = HashSet::new();
    let mut sent = 0;
    for round in 0..5 {
        let broker = TestBroker::start_with(wishes()).await;
        let mut publishers = Vec::new();
        for publisher in 0..8 {
            let (connection, channel) = confirming(&broker).await;
            publishers.push(tokio::spawn(async move {
                let _open = connection;
                let mut kept = Vec::new();
                for number in 0.. {
                    let body = format!("{round}/{publisher}/{number} {}", "x".repeat(400));
                    match confirmed(&channel, QUEUE, body.as_bytes()).await {
                        Ok(true) => kept.push(body.into_bytes()),
                        Ok(false) => panic!("refused"),
                        Err(_) => return (number + 1, kept),
                    }
                }
                unreachable!()
            }));
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        docker(&["kill", &broker.name]).unwrap();
        for publisher in publishers {
            let (tried, kept) = publisher.await.unwrap();
            assert!(!kept.is_empty(), "a publisher had no message confirmed");
            sent += tried;
            promised.extend(kept);
        }
    }
    let broker = TestBroker::start_with(wishes()).await;
    let found = take_all(&broker).await;
    let there: HashSet<_> = found.iter().cloned().collect();
    let lost = promised.difference(&there).count();
    println!(
        "sent {sent}, confirmed {}, there {}, lost {lost}",
        promised.len(),
        found.len()
    );
    assert_eq!(lost, 0, "confirmed messages are gone");
    assert_eq!(there.len(), found.len(), "messages appear twice");
    // What was acknowledged is gone, after another kill too: `take_all` closed
    // its connection, so the broker has read every acknowledgement.
    docker(&["kill", &broker.name]).unwrap();
    drop(broker);
    let broker = TestBroker::start_with(wishes()).await;
    assert_eq!(broker.waiting(QUEUE).await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_consumer_loses_nothing_and_a_rejected_message_goes() {
    let broker = TestBroker::start().await;
    let bodies: Vec<_> = (0..10).map(|n| format!("{n}").into_bytes()).collect();
    broker.publish(QUEUE, &bodies).await;

    let (connection, channel) = broker.channel().await;
    channel
        .basic_qos(4, BasicQosOptions::default())
        .await
        .unwrap();
    let mut consumer = channel
        .basic_consume(
            QUEUE.into(),
            "".into(),
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await
        .unwrap();
    let mut held = Vec::new();
    for expected in &bodies[..4] {
        let delivery = consumer.next().await.unwrap().unwrap();
        assert_eq!(&delivery.data, expected, "in the order of arrival");
        held.push(delivery);
    }
    // Four without an answer are the most, so the fifth does not come.
    let fifth = tokio::time::timeout(Duration::from_secs(1), consumer.next()).await;
    assert!(fifth.is_err(), "more than the agreed number was delivered");
    // "0" is stored, "1" is rubbish; "2" and "3" are in hand when it is lost.
    held[0].ack(BasicAckOptions::default()).await.unwrap();
    held[1]
        .reject(BasicRejectOptions { requeue: false })
        .await
        .unwrap();
    for _ in 0..2 {
        held.push(consumer.next().await.unwrap().unwrap());
    }
    drop(consumer);
    drop(channel);
    drop(connection);

    let deadline = Instant::now() + Duration::from_secs(10);
    while broker.waiting(QUEUE).await != 8 {
        assert!(Instant::now() < deadline, "they did not come back");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(take_all(&broker).await, bodies[2..]);

    // `multiple` answers for everything up to that message.
    broker.publish(QUEUE, &bodies).await;
    let (connection, channel) = broker.channel().await;
    let mut last = None;
    for _ in 0..6 {
        last = channel
            .basic_get(QUEUE.into(), Default::default())
            .await
            .unwrap();
    }
    last.unwrap()
        .ack(BasicAckOptions { multiple: true })
        .await
        .unwrap();
    connection.close(200, "".into()).await.unwrap();
    assert_eq!(take_all(&broker).await, bodies[6..]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_for_no_queue_is_not_taken_for_kept() {
    let broker = TestBroker::start().await;
    let (connection, channel) = confirming(&broker).await;
    assert_eq!(confirmed(&channel, QUEUE, b"kept").await, Ok(true));
    assert_eq!(confirmed(&channel, "nowhere", b"lost").await, Ok(false));
    connection.close(200, "".into()).await.unwrap();
    // An existing queue with other properties is an error, not a silent change.
    let (_connection, channel) = broker.channel().await;
    assert!(channel
        .queue_declare(QUEUE.into(), Default::default(), FieldTable::default())
        .await
        .is_err());
}

/// The disk fills up: refused, not lost, and it goes on when there is room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_disk_refuses_messages_and_keeps_those_confirmed() {
    let broker = TestBroker::start_with(Wishes {
        size: Some("160m"),
        settings: Some("s/^free_disk_min.*/free_disk_min = 67108864/"),
        ..Wishes::default()
    })
    .await;
    let (_connection, channel) = confirming(&broker).await;
    let mut kept = 0;
    for _ in 0..50 {
        assert_eq!(
            confirmed(&channel, QUEUE, &vec![b'x'; 10_000]).await,
            Ok(true)
        );
        kept += 1;
    }
    // Somebody else takes most of the rest of the disk.
    broker
        .inside("dd if=/dev/zero of=/var/lib/lavinmq/other bs=1M count=150 2>/dev/null; true")
        .unwrap();
    println!("{}", broker.inside("df -h /var/lib/lavinmq").unwrap());
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut current = channel;
    let refusal = loop {
        match confirmed(&current, QUEUE, &vec![b'x'; 10_000]).await {
            Ok(true) => kept += 1,
            Ok(false) => break "answered with a refusal".to_string(),
            Err(error) => break error,
        }
        assert!(Instant::now() < deadline, "the full disk went unnoticed");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    println!("refused after {kept}: {refusal}");
    let (_other, again) = confirming(&broker).await;
    assert_ne!(
        confirmed(&again, QUEUE, b"still full").await,
        Ok(true),
        "confirmed on a full disk"
    );

    // Reading goes on, and what was confirmed is all there.
    let taken = take_all(&broker).await;
    assert_eq!(taken.len(), kept);
    assert!(taken.iter().all(|body| *body == vec![b'x'; 10_000]));
    let ends = broker.inside("cat /tmp/ends 2>/dev/null | wc -l");
    assert_eq!(ends, Ok("0".into()), "the broker ended");

    broker.inside("rm /var/lib/lavinmq/other").unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (_open, channel) = confirming(&broker).await;
        current = channel;
        if confirmed(&current, QUEUE, b"room again").await == Ok(true) {
            break;
        }
        assert!(Instant::now() < deadline, "it did not recover");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(broker.waiting(QUEUE).await, 1);
}

/// A broker that starts while the disk is full refuses, and takes messages again by
/// itself as soon as it has looked at the disk once more: `stats_interval` decides
/// when. With the interval of the game that is after a second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_on_a_full_disk_refuses_only_until_the_next_look_at_it() {
    for (settings, recovers) in [
        ("s/^free_disk_min.*/free_disk_min = 0/", true),
        (NO_LOOK_AT_THE_DISK, false),
    ] {
        let broker = TestBroker::start_with(Wishes {
            size: Some("160m"),
            settings: Some(settings),
            ..Wishes::default()
        })
        .await;
        let (_open, channel) = confirming(&broker).await;
        assert_eq!(confirmed(&channel, QUEUE, b"room").await, Ok(true));
        broker.go_down().await;
        // One megabyte is left, enough to start.
        broker
            .inside("dd if=/dev/zero of=/var/lib/lavinmq/other bs=64k 2>/dev/null; truncate -s -1M /var/lib/lavinmq/other")
            .unwrap();
        broker.come_back().await;
        let (_open, channel) = confirming(&broker).await;
        let answer = confirmed(&channel, QUEUE, b"no room").await;
        assert_ne!(answer, Ok(true), "confirmed on a full disk");
        broker.inside("rm /var/lib/lavinmq/other").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let recovered = loop {
            let (_open, channel) = confirming(&broker).await;
            let answer = confirmed(&channel, QUEUE, b"room again").await;
            println!("{settings}: {answer:?}");
            if answer == Ok(true) {
                break true;
            }
            if Instant::now() > deadline {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        };
        assert_eq!(recovered, recovers, "{settings}");
    }
}

/// The alarm for a full disk is off: no reserve, and a look at it every ten minutes.
const NO_LOOK_AT_THE_DISK: &str =
    "s/^free_disk_min.*/free_disk_min = 0/; s/^stats_interval.*/stats_interval = 600000/";

/// Again and again the disk is full to the last byte in the middle of publishing, and
/// the broker does not look at the free space in time: its alarm is as good as off
/// here. It may end then, and Docker starts it again; but it confirms nothing that it
/// has not kept, and comes back as soon as there is room.
///
/// `BROKER_TEST_VOLUME` names a small volume with a file system of its own to do this
/// on instead of memory, and `BROKER_TEST_ROUNDS` the number of times.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_disk_that_fills_at_once_costs_nothing_that_was_confirmed() {
    let volume = std::env::var("BROKER_TEST_VOLUME").ok();
    let rounds = std::env::var("BROKER_TEST_ROUNDS").map_or(12, |text| text.parse().unwrap());
    let broker = TestBroker::start_with(Wishes {
        volume: volume.as_deref(),
        size: Some("160m"),
        settings: Some(NO_LOOK_AT_THE_DISK),
        ..Wishes::default()
    })
    .await;
    let mut promised = HashSet::new();
    let mut sent = HashSet::new();
    for round in 0..rounds {
        let mut publishers = Vec::new();
        for publisher in 0..4 {
            let (connection, channel) = confirming(&broker).await;
            publishers.push(tokio::spawn(async move {
                let _open = connection;
                let (mut tried, mut kept) = (Vec::new(), Vec::new());
                for number in 0.. {
                    let size = 200 + 700 * (number % 14);
                    let body = format!("{round}/{publisher}/{number} {}", "x".repeat(size));
                    tried.push(body.clone().into_bytes());
                    match confirmed(&channel, QUEUE, body.as_bytes()).await {
                        Ok(true) => kept.push(body.into_bytes()),
                        // The end of the broker, or its refusal if it has noticed.
                        Ok(false) | Err(_) => break,
                    }
                }
                (tried, kept)
            }));
        }
        // Never at the same point of the work.
        tokio::time::sleep(Duration::from_millis(100 + 130 * round)).await;
        broker
            .inside("dd if=/dev/zero of=/var/lib/lavinmq/other bs=64k 2>/dev/null; dd if=/dev/zero of=/var/lib/lavinmq/rest bs=1k 2>/dev/null; true")
            .unwrap();
        for publisher in publishers {
            let (tried, kept) = tokio::time::timeout(Duration::from_secs(60), publisher)
                .await
                .expect("the full disk went unnoticed")
                .unwrap();
            sent.extend(tried);
            promised.extend(kept);
        }
        broker
            .inside("rm -f /var/lib/lavinmq/other /var/lib/lavinmq/rest")
            .unwrap();
        // Nobody helps it, except Docker, which starts what has ended.
        broker.wait_until_up().await;
    }
    let ends = broker.inside("cat /tmp/ends 2>/dev/null | wc -l").unwrap();
    let found = take_all(&broker).await;
    let there: HashSet<_> = found.iter().cloned().collect();
    let lost = promised.difference(&there).count();
    println!(
        "{rounds} times full, ended {ends} times; sent {}, confirmed {}, there {}, lost {lost}",
        sent.len(),
        promised.len(),
        found.len()
    );
    assert_eq!(lost, 0, "confirmed messages are gone");
    assert_eq!(there.len(), found.len(), "messages appear twice");
    assert!(there.is_subset(&sent), "a message is there in part only");
    // If its last start was still on the full disk, it refuses until it looks at the
    // disk again, which these settings put off for ten minutes: another start looks.
    // `a_start_on_a_full_disk_…` shows that the game's settings need no such help.
    broker.go_down().await;
    broker.come_back().await;
    let (_open, channel) = confirming(&broker).await;
    assert_eq!(confirmed(&channel, QUEUE, b"room again").await, Ok(true));
}

/// A queue that nobody reads refuses when it is full, and never drops what it has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_queue_refuses_messages() {
    let broker = TestBroker::start().await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let limit = broker.inside("lavinmqctl list_policies").unwrap();
        if limit.contains("1073741824") && limit.contains("reject-publish") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the queues have no limit: {limit}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // The same with less, so that it does not take a gigabyte.
    broker
        .inside(r#"lavinmqctl set_policy --apply-to queues queue-limit '.*' '{"max-length-bytes": 100000, "overflow": "reject-publish"}'"#)
        .unwrap();
    let (_open, channel) = confirming(&broker).await;
    let mut kept = 0;
    while confirmed(&channel, QUEUE, format!("{kept:01000}").as_bytes()).await == Ok(true) {
        kept += 1;
        assert!(kept < 200, "there is no limit");
    }
    assert!(kept > 50, "only {kept}");
    assert_eq!(confirmed(&channel, QUEUE, &[b'x'; 1000]).await, Ok(false));
    let taken = take_all(&broker).await;
    assert_eq!(taken.len(), kept);
    assert_eq!(taken[0], format!("{:01000}", 0).into_bytes());
    assert_eq!(confirmed(&channel, QUEUE, b"room again").await, Ok(true));
}

/// One account, the one of the settings; never `guest`, and never one of before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_account_of_the_settings_exists() {
    let volume = Volume(unique("universus-testbroker-accounts"));
    let start = |password| {
        TestBroker::start_with(Wishes {
            volume: Some(&volume.0),
            password: Some(password),
            ..Wishes::default()
        })
    };
    let strangers = |broker: &TestBroker, others: &[&str]| {
        let mut urls = vec![
            broker.url_as("guest", "guest"),
            broker.url_as("guest", ""),
            broker.url_as(USER, ""),
        ];
        urls.extend(others.iter().map(|password| broker.url_as(USER, password)));
        urls
    };
    let broker = start("first").await;
    for url in strangers(&broker, &["second"]) {
        let refusal = try_connect_to(&url)
            .await
            .expect_err("let in")
            .to_lowercase();
        assert!(refusal.contains("refused"), "{refusal}");
    }
    broker.publish(QUEUE, &[b"kept".to_vec()]).await;
    // Whoever adds an account by hand has it until the next start.
    broker.inside("lavinmqctl add_user by-hand secret").unwrap();
    broker.go_down().await;
    drop(broker);

    let broker = start("second").await;
    for url in strangers(&broker, &["first"]) {
        assert!(try_connect_to(&url).await.is_err(), "let in");
    }
    let accounts = broker.inside("lavinmqctl list_users --silent").unwrap();
    assert!(
        accounts.contains(USER) && !accounts.contains("by-hand"),
        "{accounts}"
    );
    assert!(!accounts.contains("guest"), "{accounts}");
    assert_eq!(broker.waiting(QUEUE).await, 1, "the messages stay");
    // Nothing that a stranger could reach besides the two ports.
    let id = broker.inside("id -u; grep CapEff /proc/1/status").unwrap();
    assert!(
        id.starts_with("10001") && id.ends_with("0000000000000000"),
        "{id}"
    );
    assert!(broker.inside("touch /usr/bin/x").is_err(), "it can write");
}

/// Many more messages than its memory holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_queue_needs_no_more_than_the_memory_limit() {
    let volume = Volume(unique("universus-testbroker-long"));
    let broker = TestBroker::start_with(Wishes {
        volume: Some(&volume.0),
        ..Wishes::default()
    })
    .await;
    let bodies = vec![vec![b'x'; 10_000]; 5_000];
    for _ in 0..10 {
        broker.publish(QUEUE, &bodies).await;
    }
    assert_eq!(broker.waiting(QUEUE).await, 50_000);
    let anonymous = broker
        .inside("awk '$1 == \"anon\" { print int($2 / 1048576) }' /sys/fs/cgroup/memory.stat")
        .unwrap();
    println!("500 MB wait; memory of its own: {anonymous} MiB");
    broker.go_down().await;
    broker.come_back().await;
    // Read as the worker reads: many at a time, one answer for each hundred.
    let (connection, channel) = broker.channel().await;
    channel
        .basic_qos(200, BasicQosOptions::default())
        .await
        .unwrap();
    let mut consumer = channel
        .basic_consume(
            QUEUE.into(),
            "".into(),
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await
        .unwrap();
    for number in 1..=50_000 {
        let delivery = tokio::time::timeout(Duration::from_secs(10), consumer.next())
            .await
            .unwrap_or_else(|_| panic!("only {number} came"))
            .unwrap()
            .unwrap();
        assert_eq!(delivery.data.len(), 10_000);
        if number % 100 == 0 {
            delivery
                .ack(BasicAckOptions { multiple: true })
                .await
                .unwrap();
        }
    }
    connection.close(200, "".into()).await.unwrap();
    assert_eq!(broker.waiting(QUEUE).await, 0);
    assert!(broker
        .inside("grep -h oom_kill /sys/fs/cgroup/memory.events")
        .unwrap()
        .contains("oom_kill 0"));
}
