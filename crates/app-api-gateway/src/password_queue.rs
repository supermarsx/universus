//! Who may have a password hashed now, and who waits.
//!
//! A hash takes 19 MiB and a processor for some hundredths of a second, on
//! purpose. So only as many run at once as the machine has room for, and the
//! others wait for a moment. Addresses take turns, so a flood from one of them
//! waits behind itself. Whoever would wait for too long is told to come back.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tokio::sync::oneshot;

/// The setting that takes the place of the estimate.
const SETTING: &str = "AUTH_PASSWORDS_AT_ONCE";
const MOST_AT_ONCE: usize = 256;
/// Argon2id as `platform_auth` uses it, with some room.
const MEMORY_OF_A_HASH: u64 = 20 * 1024 * 1024;
const LONGEST_WAIT: Duration = if cfg!(test) {
    Duration::from_millis(150)
} else {
    Duration::from_secs(8)
};

/// Whose password it is about, as far as that is known.
#[derive(Debug, Clone, Default)]
pub struct Asker {
    /// The block of the network address. Without it the account takes its turn.
    pub address: Option<String>,
    pub account: Option<String>,
}

impl Asker {
    pub fn account(account: &str) -> Self {
        Self {
            address: None,
            account: Some(account.to_string()),
        }
    }

    fn source(&self) -> String {
        match (&self.address, &self.account) {
            (Some(address), _) => format!("address {address}"),
            (None, Some(account)) => format!("account {account}"),
            (None, None) => "unknown".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Limits {
    at_once: usize,
    /// One address leaves room for others, even while nobody else is there.
    at_once_per_source: usize,
    at_once_per_account: usize,
    waiting: usize,
    waiting_per_source: usize,
    waiting_per_account: usize,
    longest_wait: Duration,
}

impl Limits {
    fn new(at_once: usize) -> Self {
        Self {
            at_once,
            at_once_per_source: (at_once - at_once.div_ceil(4)).max(1),
            at_once_per_account: 2.min(at_once),
            waiting: 128 * at_once,
            waiting_per_source: 32 * at_once,
            waiting_per_account: 8,
            longest_wait: LONGEST_WAIT,
        }
    }
}

pub struct PasswordQueue {
    limits: Limits,
    state: Mutex<State>,
    threads: OnceLock<Option<tokio::runtime::Handle>>,
}

#[derive(Default)]
struct State {
    running: Counts,
    running_accounts: Counts,
    waiting_accounts: Counts,
    waiting: HashMap<String, VecDeque<Waiting>>,
    /// The sources that wait, the next one first.
    turns: VecDeque<String>,
    last_id: u64,
}

struct Waiting {
    id: u64,
    account: Option<String>,
    call: oneshot::Sender<Turn>,
}

#[derive(Default)]
struct Counts {
    each: HashMap<String, usize>,
    all: usize,
}

impl Counts {
    fn of(&self, name: &str) -> usize {
        self.each.get(name).copied().unwrap_or(0)
    }

    fn add(&mut self, name: &str) {
        *self.each.entry(name.to_string()).or_default() += 1;
        self.all += 1;
    }

    fn remove(&mut self, name: &str) {
        if let Some(count) = self.each.get_mut(name) {
            *count -= 1;
            self.all -= 1;
            if *count == 0 {
                self.each.remove(name);
            }
        }
    }
}

/// Room for one hash, given back when this is dropped.
pub struct Turn {
    queue: Arc<PasswordQueue>,
    source: String,
    account: Option<String>,
    /// Others may have changed something meanwhile.
    pub waited: bool,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let called = {
            let mut state = self.queue.lock();
            state.running.remove(&self.source);
            if let Some(account) = &self.account {
                state.running_accounts.remove(account);
            }
            self.queue.call_next(&mut state)
        };
        call(called);
    }
}

/// Takes somebody out of the queue who no longer waits.
struct Place<'a> {
    queue: &'a PasswordQueue,
    source: &'a str,
    id: u64,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut state = self.queue.lock();
        let found = state.waiting.get(self.source).and_then(|line| {
            line.iter()
                .position(|waiting| waiting.id == self.id)
                .map(|index| (index, line.len()))
        });
        if let Some((index, _)) = found {
            let _ = state.take(self.source, index);
        }
    }
}

type Call = (oneshot::Sender<Turn>, Turn);

/// Not under the lock: a turn that nobody takes is given back at once.
fn call(called: Vec<Call>) {
    for (sender, turn) in called {
        let _ = sender.send(turn);
    }
}

impl State {
    /// Removes one who waits, and the source with its last one.
    fn take(&mut self, source: &str, index: usize) -> Option<Waiting> {
        let line = self.waiting.get_mut(source)?;
        let waiting = line.remove(index)?;
        if line.is_empty() {
            self.waiting.remove(source);
            self.turns.retain(|other| other != source);
        }
        self.waiting_accounts
            .remove(waiting.account.as_deref().unwrap_or_default());
        Some(waiting)
    }

    fn waiting(&self) -> usize {
        self.waiting_accounts.all
    }
}

impl PasswordQueue {
    /// The one of this process.
    pub fn shared() -> &'static Arc<Self> {
        static SHARED: OnceLock<Arc<PasswordQueue>> = OnceLock::new();
        SHARED.get_or_init(|| {
            let at_once = at_once(
                std::env::var(SETTING).ok().as_deref(),
                std::thread::available_parallelism().map_or(1, usize::from),
                free_memory(),
            );
            tracing::info!(at_once, "passwords are checked side by side");
            Self::new(Limits::new(at_once))
        })
    }

    fn new(limits: Limits) -> Arc<Self> {
        Arc::new(Self {
            limits,
            state: Mutex::default(),
            threads: OnceLock::new(),
        })
    }

    /// Does the work of a turn on a thread of this queue. A thread keeps the
    /// memory of its last hash on Linux, so there are never more of them than
    /// may work at once. The threads for blocking work that everybody shares
    /// grew to hundreds: a turn goes on to the next one while its thread is
    /// still busy.
    pub async fn work<T, F>(turn: Turn, work: F) -> Option<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let queue = Arc::clone(&turn.queue);
        let threads = queue.threads.get_or_init(|| {
            let threads = tokio::runtime::Builder::new_current_thread()
                .thread_name("password")
                .max_blocking_threads(queue.limits.at_once)
                .build();
            match threads {
                // It lives as long as the process: ending it would wait.
                Ok(threads) => Some(Box::leak(Box::new(threads)).handle().clone()),
                Err(error) => {
                    tracing::error!(%error, "no threads for passwords");
                    None
                }
            }
        });
        threads
            .as_ref()?
            .spawn_blocking(move || {
                // The turn ends with the work, not with a request that is given
                // up while the hash still runs.
                let _turn = turn;
                work()
            })
            .await
            .ok()
    }

    #[cfg(test)]
    pub fn at_once(&self) -> usize {
        self.limits.at_once
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Nothing in here panics half way.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `None` if there are too many before, or it takes too long.
    pub async fn turn(self: &Arc<Self>, asker: Asker) -> Option<Turn> {
        let source = asker.source();
        let (id, mut called) = {
            let mut state = self.lock();
            if state.waiting() == 0 && self.has_room(&state, &source, asker.account.as_deref()) {
                return Some(self.start(&mut state, source, asker.account, false));
            }
            let account = asker.account.as_deref().unwrap_or_default();
            let line = state.waiting.get(&source).map_or(0, VecDeque::len);
            if line >= self.limits.waiting_per_source
                || (!account.is_empty()
                    && state.waiting_accounts.of(account) >= self.limits.waiting_per_account)
            {
                return None;
            }
            if state.waiting() >= self.limits.waiting {
                // Whoever sent the most makes room.
                let (longest, length) = state
                    .waiting
                    .iter()
                    .map(|(source, line)| (source.clone(), line.len()))
                    .max_by_key(|(_, length)| *length)?;
                if length <= line + 1 {
                    return None;
                }
                state.take(&longest, length - 1);
            }
            state.last_id += 1;
            let id = state.last_id;
            let (call, called) = oneshot::channel();
            state.waiting_accounts.add(account);
            if line == 0 {
                state.turns.push_back(source.clone());
            }
            state
                .waiting
                .entry(source.clone())
                .or_default()
                .push_back(Waiting {
                    id,
                    account: asker.account,
                    call,
                });
            (id, called)
        };
        // There may be room for this one although others wait.
        let now = {
            let mut state = self.lock();
            self.call_next(&mut state)
        };
        call(now);
        let _place = Place {
            queue: self,
            source: &source,
            id,
        };
        match tokio::time::timeout(self.limits.longest_wait, &mut called).await {
            Ok(turn) => turn.ok(),
            Err(_) => {
                tracing::warn!("a password was not checked in time");
                None
            }
        }
    }

    fn has_room(&self, state: &State, source: &str, account: Option<&str>) -> bool {
        state.running.all < self.limits.at_once
            && state.running.of(source) < self.limits.at_once_per_source
            && account.is_none_or(|account| {
                state.running_accounts.of(account) < self.limits.at_once_per_account
            })
    }

    fn start(
        self: &Arc<Self>,
        state: &mut State,
        source: String,
        account: Option<String>,
        waited: bool,
    ) -> Turn {
        state.running.add(&source);
        if let Some(account) = &account {
            state.running_accounts.add(account);
        }
        Turn {
            queue: Arc::clone(self),
            source,
            account,
            waited,
        }
    }

    /// Everybody for whom there is room now, one of each source in turn.
    fn call_next(self: &Arc<Self>, state: &mut State) -> Vec<Call> {
        let mut called = Vec::new();
        while state.running.all < self.limits.at_once {
            let next = state.turns.iter().find_map(|source| {
                let index = state.waiting[source]
                    .iter()
                    .position(|waiting| self.has_room(state, source, waiting.account.as_deref()))?;
                Some((source.clone(), index))
            });
            let Some((source, index)) = next else {
                break;
            };
            let Some(waiting) = state.take(&source, index) else {
                break;
            };
            if state.waiting.contains_key(&source) {
                state.turns.retain(|other| *other != source);
                state.turns.push_back(source.clone());
            }
            let turn = self.start(state, source, waiting.account, true);
            called.push((waiting.call, turn));
        }
        called
    }
}

/// One for each processor, in at most a quarter of the memory that is free.
fn at_once(setting: Option<&str>, processors: usize, free_memory: Option<u64>) -> usize {
    if let Some(text) = setting.map(str::trim).filter(|text| !text.is_empty()) {
        match text.parse::<usize>() {
            Ok(number) if (1..=MOST_AT_ONCE).contains(&number) => return number,
            _ => tracing::error!("{SETTING} must be 1 to {MOST_AT_ONCE}; it is not used"),
        }
    }
    let fit = free_memory.map_or(usize::MAX, |bytes| {
        usize::try_from(bytes / 4 / MEMORY_OF_A_HASH).unwrap_or(usize::MAX)
    });
    processors.max(2).min(fit).clamp(1, MOST_AT_ONCE)
}

/// What the machine has left, or the container may use. Unknown on Windows.
fn free_memory() -> Option<u64> {
    let container = std::fs::read_to_string("/sys/fs/cgroup/memory.max")
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok());
    let machine = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| available(&text));
    match (container, machine) {
        (Some(container), Some(machine)) => Some(container.min(machine)),
        (container, machine) => container.or(machine),
    }
}

fn available(meminfo: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kilobytes = line.trim().trim_end_matches("kB").trim();
    kilobytes.parse::<u64>().ok().map(|number| number * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(address: &str, account: &str) -> Asker {
        Asker {
            address: Some(address.to_string()),
            account: Some(account.to_string()),
        }
    }

    fn queue(at_once: usize) -> Arc<PasswordQueue> {
        PasswordQueue::new(Limits {
            longest_wait: Duration::from_secs(5),
            ..Limits::new(at_once)
        })
    }

    /// Asks, and is in the queue when this returns.
    async fn ask(
        queue: &Arc<PasswordQueue>,
        asker: Asker,
    ) -> tokio::task::JoinHandle<Option<Turn>> {
        let before = queue.lock().last_id;
        let queue_of_task = Arc::clone(queue);
        let task = tokio::spawn(async move { queue_of_task.turn(asker).await });
        while queue.lock().last_id == before && !task.is_finished() {
            tokio::task::yield_now().await;
        }
        task
    }

    fn is_empty(queue: &PasswordQueue) -> bool {
        let state = queue.lock();
        state.running.all == 0
            && state.running.each.is_empty()
            && state.running_accounts.each.is_empty()
            && state.waiting_accounts.each.is_empty()
            && state.waiting.is_empty()
            && state.turns.is_empty()
    }

    #[test]
    fn the_size_follows_processors_memory_and_the_setting() {
        const GIB: u64 = 1024 * 1024 * 1024;
        assert_eq!(at_once(None, 16, None), 16);
        assert_eq!(at_once(None, 1, Some(8 * GIB)), 2);
        assert_eq!(at_once(None, 16, Some(GIB / 2)), 6);
        assert_eq!(at_once(None, 16, Some(1)), 1);
        assert_eq!(at_once(Some(" 40 "), 2, Some(1)), 40);
        assert_eq!(at_once(Some(""), 3, None), 3);
        for unusable in ["0", "257", "many"] {
            assert_eq!(at_once(Some(unusable), 3, None), 3, "{unusable}");
        }
        let meminfo = "MemTotal:  9 kB\nMemAvailable:   2048 kB\n";
        assert_eq!(available(meminfo), Some(2048 * 1024));
    }

    #[tokio::test]
    async fn a_flood_from_one_address_does_not_hold_up_others() {
        let queue = queue(4);
        let mut flood = Vec::new();
        for number in 0..40 {
            flood.push(ask(&queue, from("flood", &format!("victim {number}"))).await);
        }
        // Three run and one place is kept free.
        assert_eq!(queue.lock().running.all, 3);
        let first = queue.turn(from("home", "player")).await.expect("at once");
        assert_eq!(queue.lock().running.all, 4);
        // Now all are taken, and the next one from elsewhere comes before the flood.
        let second = ask(&queue, from("office", "colleague")).await;
        drop(first);
        let second = second.await.unwrap().expect("the next turn");
        assert!(second.waited);
        assert_eq!(queue.lock().waiting(), 37);
        drop(second);
        for task in &flood {
            task.abort();
        }
        for task in flood {
            drop(task.await);
        }
        assert!(is_empty(&queue));
    }

    #[tokio::test]
    async fn a_flood_on_one_account_does_not_hold_up_others() {
        let queue = queue(4);
        let mut flood = Vec::new();
        for number in 0..30 {
            flood.push(ask(&queue, from(&format!("bot {number}"), "victim")).await);
        }
        {
            let state = queue.lock();
            // Two run, eight wait, and the others were refused.
            assert_eq!((state.running.all, state.waiting()), (2, 8));
        }
        let other = queue.turn(from("home", "player")).await;
        assert!(other.is_some_and(|turn| turn.waited), "past those who wait");
        for task in &flood {
            task.abort();
        }
    }

    #[tokio::test]
    async fn addresses_take_turns_and_each_keeps_its_order() {
        let queue = queue(1);
        let running = queue.turn(from("a", "a0")).await.unwrap();
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for (address, account) in [
            ("a", "a1"),
            ("a", "a2"),
            ("a", "a3"),
            ("b", "b1"),
            ("c", "c1"),
        ] {
            let waiting = ask(&queue, from(address, account)).await;
            let order = Arc::clone(&order);
            tasks.push(tokio::spawn(async move {
                let turn = waiting.await.unwrap().unwrap();
                order.lock().unwrap().push(account);
                drop(turn);
            }));
        }
        drop(running);
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), ["a1", "b1", "c1", "a2", "a3"]);
        assert!(is_empty(&queue));
    }

    #[tokio::test]
    async fn a_full_queue_takes_a_newcomer_and_drops_the_last_of_the_longest_line() {
        let queue = PasswordQueue::new(Limits {
            waiting: 6,
            longest_wait: Duration::from_secs(5),
            ..Limits::new(1)
        });
        let running = queue.turn(from("a", "a0")).await.unwrap();
        let mut flood = Vec::new();
        for number in 0..6 {
            flood.push(ask(&queue, from("flood", &format!("victim {number}"))).await);
        }
        assert!(queue.turn(from("flood", "one more")).await.is_none());
        let newcomer = ask(&queue, from("home", "player")).await;
        assert!(
            flood.pop().unwrap().await.unwrap().is_none(),
            "the last one"
        );
        assert_eq!(queue.lock().waiting(), 6);
        drop(running);
        // One of the flood was there first. Its turn ends here, and the newcomer
        // comes before the other four.
        assert!(flood.remove(0).await.unwrap().is_some());
        let turn = newcomer.await.unwrap();
        assert!(turn.is_some());
        assert_eq!(queue.lock().waiting(), 4);
    }

    /// Every thread keeps the memory of a hash, see [`PasswordQueue::work`].
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn no_more_threads_than_passwords_at_once() {
        let queue = queue(3);
        let tasks = (0..200)
            .map(|number| {
                let queue = Arc::clone(&queue);
                tokio::spawn(async move {
                    let address = format!("address {}", number % 7);
                    let turn = queue.turn(from(&address, &format!("{number}"))).await;
                    PasswordQueue::work(turn.expect("a turn"), || {
                        std::thread::sleep(Duration::from_millis(1));
                        std::thread::current().id()
                    })
                    .await
                    .expect("the work is done")
                })
            })
            .collect::<Vec<_>>();
        let mut threads = std::collections::HashSet::new();
        for task in tasks {
            threads.insert(task.await.unwrap());
        }
        assert!(threads.len() <= 3, "{} threads", threads.len());
        assert!(is_empty(&queue));
    }

    #[tokio::test]
    async fn whoever_waits_too_long_or_leaves_is_forgotten() {
        let queue = PasswordQueue::new(Limits {
            longest_wait: Duration::from_millis(20),
            ..Limits::new(1)
        });
        let running = queue.turn(from("a", "a0")).await.unwrap();
        assert!(queue.turn(from("b", "b0")).await.is_none());
        let leaving = ask(&queue, from("c", "c0")).await;
        leaving.abort();
        drop(leaving.await);
        drop(running);
        assert!(is_empty(&queue));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn never_more_at_once_than_allowed_and_nobody_is_lost() {
        let queue = queue(3);
        let tasks = (0..200)
            .map(|number| {
                let queue = Arc::clone(&queue);
                tokio::spawn(async move {
                    let address = format!("address {}", number % 7);
                    let turn = queue.turn(from(&address, &format!("{number}"))).await;
                    let turn = turn.expect("a turn");
                    assert!(queue.lock().running.all <= 3);
                    tokio::time::sleep(Duration::from_micros(300)).await;
                    drop(turn);
                })
            })
            .collect::<Vec<_>>();
        for task in tasks {
            task.await.unwrap();
        }
        assert!(is_empty(&queue));
    }
}
