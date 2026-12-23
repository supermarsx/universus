//! How a service ends when it is told to stop: it takes nothing new, finishes what
//! it has in hand and leaves the rest to its lease or to the next start. Docker
//! says so with SIGTERM and kills later (`stop_grace_period`).

use std::future::{Future, IntoFuture};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{sleep, timeout, Instant};

use crate::http;

/// Longer than a load balancer needs to notice that `/health` fails.
const DRAIN: Duration = Duration::from_secs(5);
/// What a worker has in hand may take this long after the word to stop.
pub const IN_HAND: Duration = Duration::from_secs(10);
/// A server ends when nobody has waited for an answer for this long, whatever
/// connections are still open: browsers keep some that they never use. It is also
/// the time for the rest of an answer that has begun.
const QUIET: Duration = Duration::from_secs(2);

static TOLD: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::channel(false).0);
static CLOSING: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::channel(false).0);

/// Whether the service was told to stop. For work that looks for more to do.
pub fn is_stopping() -> bool {
    *TOLD.borrow()
}

/// Becomes true when a worker is told to stop, by Ctrl-C as well. Needs a Tokio
/// runtime.
pub fn stopping() -> watch::Receiver<bool> {
    static LISTENING: AtomicBool = AtomicBool::new(false);
    if !LISTENING.swap(true, Ordering::AcqRel) {
        let termination = termination();
        tokio::spawn(async move {
            tokio::select! {
                () = termination => {}
                () = interrupt() => {}
            }
            told();
        });
    }
    TOLD.subscribe()
}

/// The work of a worker. It ends by itself after [`stopping`]; if what it has in
/// hand takes longer than `limit`, it is dropped and this is `None`. Another
/// worker, or this one after its start, takes it up when its lease has run out.
pub async fn finish_within<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    finish(stopping(), limit, work).await
}

async fn finish<T>(
    mut stop: watch::Receiver<bool>,
    limit: Duration,
    work: impl Future<Output = T>,
) -> Option<T> {
    tokio::pin!(work);
    tokio::select! {
        biased;
        done = &mut work => return Some(done),
        _ = stop.wait_for(|stopping| *stopping) => {}
    }
    let done = timeout(limit, work).await.ok();
    if done.is_none() {
        tracing::warn!(?limit, "work in hand is left to its lease");
    }
    done
}

/// Ends when a server was told to stop and may close its port. In between
/// `/health` and `/ready` fail, so that a load balancer sends new requests elsewhere
/// while the old ones are still answered.
pub async fn asked_to_stop() {
    termination().await;
    told();
    sleep(DRAIN).await;
    CLOSING.send_replace(true);
}

/// Runs a server that closes its port after [`asked_to_stop`]. It waits for the
/// answers under way, but not for connections on which nobody asks anything.
pub async fn until_stopped<E>(server: impl IntoFuture<Output = Result<(), E>>) -> Result<(), E> {
    let closed = async {
        let mut closing = CLOSING.subscribe();
        // The sender is never dropped.
        let _ = closing.wait_for(|closing| *closing).await;
        last_answers().await;
    };
    tokio::select! {
        biased;
        ended = server.into_future() => ended,
        () = closed => Ok(()),
    }
}

/// Until nobody waits for an answer of a server that takes no new requests.
pub async fn last_answers() {
    nobody_waits(http::in_flight).await;
}

async fn nobody_waits(in_flight: impl Fn() -> u64) {
    let end = Instant::now() + IN_HAND;
    let mut busy = Instant::now();
    while busy.elapsed() < QUIET {
        sleep(Duration::from_millis(100)).await;
        let waiting = in_flight();
        if waiting > 0 {
            busy = Instant::now();
        }
        if busy > end {
            tracing::warn!(waiting, "requests are left without an answer");
            return;
        }
    }
}

fn told() {
    tracing::info!("told to stop");
    TOLD.send_replace(true);
}

/// The signal is caught from the call on, not only from the first look.
#[cfg(unix)]
fn termination() -> impl Future<Output = ()> {
    use tokio::signal::unix::{signal, SignalKind};
    let signal = signal(SignalKind::terminate());
    async move {
        match signal {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "the signal to stop cannot be received");
                std::future::pending::<()>().await;
            }
        }
    }
}

/// Windows has no such signal. Ctrl-C ends a server at once, as ever.
#[cfg(not(unix))]
fn termination() -> impl Future<Output = ()> {
    std::future::pending()
}

async fn interrupt() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        tracing::error!(%error, "Ctrl-C cannot be received");
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[tokio::test(start_paused = true)]
    async fn wrk_005_work_in_hand_is_finished_or_left_after_its_time() {
        let (say, stop) = watch::channel(false);
        let start = Instant::now();
        let long_before = finish(stop.clone(), IN_HAND, sleep(IN_HAND * 5)).await;
        assert!(long_before.is_some(), "nobody said stop");
        assert_eq!(start.elapsed().as_secs(), 50);

        say.send_replace(true);
        let start = Instant::now();
        let short = finish(stop.clone(), IN_HAND, sleep(SECOND * 4)).await;
        assert!(short.is_some());
        assert_eq!(start.elapsed().as_secs(), 4);
        let start = Instant::now();
        let endless = finish(stop, IN_HAND, std::future::pending::<()>()).await;
        assert!(endless.is_none());
        assert_eq!(start.elapsed().as_secs(), 10);
    }

    #[tokio::test(start_paused = true)]
    async fn wrk_005_a_server_waits_for_answers_and_not_for_connections() {
        let start = Instant::now();
        nobody_waits(|| 0).await;
        assert_eq!(start.elapsed().as_secs(), 2);

        let start = Instant::now();
        nobody_waits(|| u64::from(start.elapsed() < SECOND * 4)).await;
        // Two seconds after the last look that saw somebody wait, a tenth of a
        // second before the answer.
        let ended = start.elapsed().as_millis();
        assert!((5_850..=6_100).contains(&ended), "{ended} ms");

        let start = Instant::now();
        nobody_waits(|| 1).await;
        assert_eq!(start.elapsed().as_secs(), 10, "nor for one that never ends");
    }
}
