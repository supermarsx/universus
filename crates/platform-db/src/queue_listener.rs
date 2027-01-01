//! A session-bound LISTEN must never occupy or return to the request pool.

use std::future::poll_fn;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{sleep, timeout};
use tokio_postgres::{tls::MakeTlsConnect, AsyncMessage, Config, NoTls, Socket};

use crate::Database;

const DEADLINE: Duration = Duration::from_secs(10);

impl Database {
    /// False until subscribed and during outages. Every notification sends
    /// true again. On (re)connect, read the queues immediately to bridge gaps.
    /// Wakeups can coalesce and callers should retain a safety poll.
    pub fn watch_gameplay_queues(&self) -> watch::Receiver<bool> {
        self.watch_commits("universus_queue_changed")
    }

    /// One warm subscription per fleet lane covers both mission and impact changes.
    pub fn watch_flights(&self) -> watch::Receiver<bool> {
        self.watch_commits("universus_flight_changed")
    }

    /// One shared listener per bot API shard for schedule changes and threats.
    pub fn watch_bots(&self) -> watch::Receiver<bool> {
        self.watch_commits("universus_bot_changed")
    }

    /// Wake the journal reader. Event data and authorization stay in the
    /// existing cursor query. This signal only says to look for new rows.
    pub fn watch_live_journal(&self) -> watch::Receiver<bool> {
        self.watch_commits("universus_live_changed")
    }

    fn watch_commits(&self, channel: &'static str) -> watch::Receiver<bool> {
        let target = self.target.clone();
        let (sender, receiver) = watch::channel(false);
        tokio::spawn(async move {
            let mut delay = 1;
            loop {
                let session = async {
                    match &target.tls {
                        Some(tls) => listen(&target.config, tls.clone(), &sender, channel).await,
                        None => listen(&target.config, NoTls, &sender, channel).await,
                    }
                };
                tokio::select! {
                    _ = sender.closed() => return,
                    _ = session => {}
                }
                let connected = *sender.borrow();
                if connected {
                    delay = 1;
                    if sender.send(false).is_err() {
                        return;
                    }
                }
                tracing::warn!(
                    delay,
                    channel,
                    "commit listener unavailable, retrying in seconds"
                );
                tokio::select! {
                    _ = sender.closed() => return,
                    _ = sleep(Duration::from_secs(delay)) => {}
                }
                delay = (delay * 2).min(30);
            }
        });
        receiver
    }
}

async fn listen<T: MakeTlsConnect<Socket>>(
    config: &Config,
    tls: T,
    sender: &watch::Sender<bool>,
    channel: &str,
) {
    let Ok(Ok((client, mut connection))) = timeout(DEADLINE, config.connect(tls)).await else {
        return;
    };
    // Poll the driver alongside the commands on this same task, so cancellation
    // drops the socket even during connection setup or an unresponsive query.
    let commands = async {
        let command = format!("LISTEN {channel}");
        let listen = client.batch_execute(&command);
        if !matches!(timeout(DEADLINE, listen).await, Ok(Ok(()))) || sender.send(true).is_err() {
            return;
        }
        loop {
            // Detect silent connection loss even on an idle universe.
            sleep(Duration::from_secs(30)).await;
            let ping = client.batch_execute("SELECT 1");
            if !matches!(timeout(DEADLINE, ping).await, Ok(Ok(()))) {
                return;
            }
        }
    };
    tokio::pin!(commands);
    loop {
        tokio::select! {
            _ = &mut commands => return,
            message = poll_fn(|cx| connection.poll_message(cx)) => match message {
                Some(Ok(AsyncMessage::Notification(notice))) => {
                    // A wakeup before the LISTEN acknowledgement is covered
                    // by the initial refresh. No payload is trusted or read.
                    let connected = *sender.borrow();
                    if connected && notice.channel() == channel && sender.send(true).is_err() {
                        return;
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform_testkit::TestDatabase;

    async fn next(receiver: &mut watch::Receiver<bool>) -> bool {
        timeout(DEADLINE, receiver.changed())
            .await
            .unwrap()
            .unwrap();
        *receiver.borrow_and_update()
    }

    #[tokio::test]
    async fn queue_listener_repeats_reconnects_and_closes_with_last_receiver() {
        let db = TestDatabase::create_empty().await;
        let client = db.client().await;
        let database = Database::from_database_url(&db.connection_url()).unwrap();
        let mut events = database.watch_gameplay_queues();
        assert!(!*events.borrow());
        assert!(next(&mut events).await);
        for _ in 0..2 {
            client
                .batch_execute("NOTIFY universus_queue_changed")
                .await
                .unwrap();
            assert!(next(&mut events).await);
        }

        // Only the test's own LISTEN session on this disposable database.
        let killed: bool = client
            .query_one(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
             WHERE datname=current_database() AND pid<>pg_backend_pid()
               AND query='LISTEN universus_queue_changed'",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        assert!(killed);
        assert!(!next(&mut events).await);
        assert!(next(&mut events).await);
        let mut other = events.clone();
        drop(events);
        client
            .batch_execute("NOTIFY universus_queue_changed")
            .await
            .unwrap();
        assert!(next(&mut other).await);
        drop(other);
        timeout(DEADLINE, async {
            loop {
                let count: i64 = client
                    .query_one(
                        "SELECT COUNT(*) FROM pg_stat_activity WHERE datname=current_database()
                     AND pid<>pg_backend_pid() AND backend_type='client backend'",
                        &[],
                    )
                    .await
                    .unwrap()
                    .get(0);
                if count == 0 {
                    return;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
    }
}
