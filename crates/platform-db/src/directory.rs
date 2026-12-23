//! Shards, the universes on them, and the names and addresses in use on all of
//! them.
//!
//! A shard is one PostgreSQL database with the full game schema; a universe
//! lives wholly on one shard. The directory says which. With one shard the
//! directory is the game database itself and nothing needs to be set up.
//!
//! The game never asks the directory while playing: the place of a universe is
//! remembered, so players who are signed in go on while the directory is down.

pub(crate) mod ids;
mod loops;
mod settings;

pub(crate) use settings::named_databases;
pub use settings::ShardSettings;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant};

use deadpool_postgres::{Pool, Runtime, Transaction};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use tokio_postgres::error::SqlState;

use crate::{normalize_account_email, Database, DbResult};

/// Connections of one shard. Every shard has its own, so one that hangs cannot
/// use up those of the others.
const SHARD_CONNECTIONS: usize = 16;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a stopped shard is answered for without being asked.
const DOWN_PAUSE: Duration = Duration::from_secs(2);
const DIRECTORY_TIMEOUT: Duration = Duration::from_secs(3);
const PREPARE_TIMEOUT: Duration = Duration::from_secs(15);
const SYNC_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest time a known place of a universe is used without asking again.
const PLACEMENTS_FRESH: Duration = Duration::from_secs(15);
const RELOAD_PAUSE: Duration = Duration::from_secs(1);
/// The same for a universe that is about to move, whose place is not used
/// without an answer from the directory.
const MOVING_FRESH: Duration = Duration::from_millis(500);
/// How long the directory shows a move before the universe may leave its shard,
/// so that every service has read it: [`PLACEMENTS_FRESH`] and an answer.
pub(crate) const MOVE_NOTICE: Duration = Duration::from_secs(25);
/// The same between closing the universe and moving its rows.
pub(crate) const CLOSED_NOTICE: Duration = Duration::from_secs(4);
const MAINTENANCE_INTERVAL: Duration = Duration::from_secs(5);
const SYNC_BATCH: i64 = 500;
const UNIVERSES_PER_SHARD: i64 = 1_000_000;
/// A registration takes at most [`REGISTRATION_TIMEOUT`]; a reservation older
/// than this belongs to one that ended.
const RESERVATION_SECONDS: i64 = 120;
/// Callers of [`ShardRouter::reserve_account`] must finish creating the account
/// within this time.
pub const REGISTRATION_TIMEOUT: Duration = Duration::from_secs(30);
/// How long an address is held for a change that is being carried out.
const EMAIL_CHANGE_CLAIM_SECONDS: i64 = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectoryError {
    /// A database did not answer. Trying again may help.
    Unavailable(String),
    /// The settings and the databases contradict each other. Somebody has to
    /// correct that; serving the shard could mix up accounts.
    Refused(String),
    /// The universe is on its way to another shard. It takes seconds.
    Moving,
}

/// What [`DirectoryError::Moving`] says, for those who only get the text.
pub const UNIVERSE_MOVING: &str = "the universe is moving to another shard";

impl std::fmt::Display for DirectoryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Refused(message) => formatter.write_str(message),
            Self::Moving => formatter.write_str(UNIVERSE_MOVING),
        }
    }
}

impl std::error::Error for DirectoryError {}

type DirectoryResult<T> = Result<T, DirectoryError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReservationError {
    /// The name or the address belongs to another account.
    Taken,
    Unavailable(String),
}

/// A name and an address held for an account that is being created.
#[derive(Debug, Clone)]
pub struct AccountReservation {
    id: i64,
    token: String,
}

/// Name and database URL of one shard.
#[derive(Clone)]
pub struct ShardConnection {
    pub shard_id: String,
    pub database_url: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Readiness {
    Pending,
    Ready,
    Refused,
}

pub struct Shard {
    shard_id: String,
    database: Database,
    /// A connection of its own, so that a busy shard does not look stopped.
    probe: Database,
    readiness: Mutex<Readiness>,
    down_until: Mutex<Option<Instant>>,
    probing: AtomicBool,
    requeued: AtomicBool,
    numbers_checked: Mutex<Option<Instant>>,
}

impl Shard {
    fn new(shard_id: String, database: Database, probe: Database) -> Self {
        Self {
            shard_id,
            database,
            probe,
            readiness: Mutex::new(Readiness::Pending),
            down_until: Mutex::new(None),
            probing: AtomicBool::new(false),
            requeued: AtomicBool::new(false),
            numbers_checked: Mutex::new(None),
        }
    }

    pub fn shard_id(&self) -> &str {
        &self.shard_id
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    /// Refuses at once while the shard is known to be stopped. Now and then one
    /// caller finds out whether it is back.
    pub async fn admit(&self) -> DirectoryResult<()> {
        {
            let mut down_until = lock(&self.down_until);
            match *down_until {
                None => return Ok(()),
                Some(until) if Instant::now() < until => return Err(self.stopped()),
                Some(_) => *down_until = Some(Instant::now() + DOWN_PAUSE + PROBE_TIMEOUT),
            }
        }
        self.probe().await
    }

    /// Call after a failure that may mean that the shard is stopped.
    pub async fn suspect(&self) {
        if lock(&self.down_until).is_some() || self.probing.swap(true, Ordering::AcqRel) {
            return;
        }
        // Also reset if the caller goes away while waiting.
        struct Done<'a>(&'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _done = Done(&self.probing);
        let _ = self.probe().await;
    }

    async fn probe(&self) -> DirectoryResult<()> {
        let answer = tokio::time::timeout(PROBE_TIMEOUT, self.probe.ping()).await;
        if matches!(answer, Ok(Ok(()))) {
            *lock(&self.down_until) = None;
            return Ok(());
        }
        // Idle connections may be to a server that is gone.
        self.database.pool.retain(|_, _| false);
        self.probe.pool.retain(|_, _| false);
        *lock(&self.down_until) = Some(Instant::now() + DOWN_PAUSE);
        tracing::warn!(shard_id = %self.shard_id, "shard does not answer");
        Err(self.stopped())
    }

    fn stopped(&self) -> DirectoryError {
        DirectoryError::Unavailable(format!("shard {} does not answer", self.shard_id))
    }

    /// Whether the shard was found to be stopped and not seen back since.
    pub fn is_down(&self) -> bool {
        lock(&self.down_until).is_some()
    }

    fn readiness(&self) -> Readiness {
        *lock(&self.readiness)
    }
}

struct Registered {
    directory_id: String,
    ordinals: HashMap<String, i32>,
}

#[derive(Clone)]
struct Place {
    shard_id: String,
    moving: bool,
    closed: bool,
}

struct Placements {
    shard_of: HashMap<i64, Place>,
    loaded_at: Instant,
}

struct Inner {
    directory: Database,
    /// The directory is the database of the first shard.
    embedded: bool,
    shards: Vec<Arc<Shard>>,
    /// Without one the router only reads the directory.
    email_key: Option<Vec<u8>>,
    registered: tokio::sync::Mutex<Option<Arc<Registered>>>,
    placements: RwLock<Option<Placements>>,
    reload: tokio::sync::Mutex<Option<Instant>>,
    preparing: tokio::sync::Mutex<Option<Instant>>,
}

/// Finds the shard of a universe or an address, and keeps names unique.
#[derive(Clone)]
pub struct ShardRouter {
    inner: Arc<Inner>,
}

impl From<Database> for ShardRouter {
    /// For a service or a test with one database.
    fn from(database: Database) -> Self {
        Self::single("shard-1", database, Vec::new())
    }
}

impl ShardRouter {
    /// One shard, which also holds the directory.
    pub fn single(shard_id: &str, database: Database, email_key: Vec<u8>) -> Self {
        Self::assemble(
            database.clone(),
            true,
            vec![Shard::new(shard_id.to_string(), database.clone(), database)],
            Some(email_key),
        )
    }

    /// Several shards. The first is the one the other services use. Without a
    /// directory URL it also holds the directory.
    pub fn connect(
        directory_url: Option<&str>,
        shards: &[ShardConnection],
        email_key: Vec<u8>,
    ) -> DbResult<Self> {
        Self::connect_with(directory_url, shards, Some(email_key))
    }

    /// For services that only need to know where things are. Shards that no
    /// gateway has entered into the directory yet are not available to them.
    pub fn connect_reader(
        directory_url: Option<&str>,
        shards: &[ShardConnection],
    ) -> DbResult<Self> {
        Self::connect_with(directory_url, shards, None)
    }

    fn connect_with(
        directory_url: Option<&str>,
        shards: &[ShardConnection],
        email_key: Option<Vec<u8>>,
    ) -> DbResult<Self> {
        let Some(first) = shards.first() else {
            return Err("no shard is configured".to_string());
        };
        for (index, shard) in shards.iter().enumerate() {
            if !valid_shard_id(&shard.shard_id) {
                return Err(format!(
                    "invalid shard name {:?}: use lower case letters, digits and '-'",
                    shard.shard_id
                ));
            }
            for other in &shards[..index] {
                if other.shard_id == shard.shard_id || other.database_url == shard.database_url {
                    return Err(format!(
                        "shards {} and {} have the same name or database",
                        other.shard_id, shard.shard_id
                    ));
                }
            }
        }
        let connected = shards
            .iter()
            .map(|shard| {
                bounded_pool(&shard.database_url, SHARD_CONNECTIONS)
                    .and_then(|database| {
                        let probe = bounded_pool(&shard.database_url, 1)?;
                        Ok(Shard::new(shard.shard_id.clone(), database, probe))
                    })
                    .map_err(|error| format!("shard {}: {error}", shard.shard_id))
            })
            .collect::<DbResult<Vec<_>>>()?;
        let external = directory_url.filter(|url| *url != first.database_url);
        if shards[1..]
            .iter()
            .any(|shard| external == Some(shard.database_url.as_str()))
        {
            return Err("the directory must be its own database or the first shard".to_string());
        }
        let directory = match external {
            Some(url) => bounded_pool(url, SHARD_CONNECTIONS)
                .map_err(|error| format!("directory: {error}"))?,
            None => connected[0].database.clone(),
        };
        Ok(Self::assemble(
            directory,
            external.is_none(),
            connected,
            email_key,
        ))
    }

    fn assemble(
        directory: Database,
        embedded: bool,
        shards: Vec<Shard>,
        email_key: Option<Vec<u8>>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                directory,
                embedded,
                shards: shards.into_iter().map(Arc::new).collect(),
                email_key,
                registered: tokio::sync::Mutex::new(None),
                placements: RwLock::new(None),
                reload: tokio::sync::Mutex::new(None),
                preparing: tokio::sync::Mutex::new(None),
            }),
        }
    }

    pub fn shards(&self) -> &[Arc<Shard>] {
        &self.inner.shards
    }

    /// The only shard, if there is only one. Its players need no directory.
    pub fn only_shard(&self) -> Option<&Arc<Shard>> {
        match self.inner.shards.as_slice() {
            [shard] => Some(shard),
            _ => None,
        }
    }

    /// The shard with this name.
    pub fn shard(&self, shard_id: &str) -> Option<&Arc<Shard>> {
        self.shards()
            .iter()
            .find(|shard| shard.shard_id == shard_id)
    }

    /// The original of everything that is the same on all shards.
    pub fn first_shard(&self) -> &Arc<Shard> {
        &self.inner.shards[0]
    }

    pub fn is_first(&self, shard: &Shard) -> bool {
        self.first_shard().shard_id == shard.shard_id
    }

    pub fn directory(&self) -> &Database {
        &self.inner.directory
    }

    pub fn directory_is_embedded(&self) -> bool {
        self.inner.embedded
    }

    /// Checks the directory and every shard at start. Contradicting settings
    /// are an error. A stopped shard is not, as long as there are others.
    pub async fn start(&self) -> DirectoryResult<()> {
        self.registered().await?;
        for shard in self.shards() {
            match self.prepare(shard).await {
                Ok(()) => {}
                Err(DirectoryError::Unavailable(error)) if self.only_shard().is_none() => {
                    tracing::error!(shard_id = %shard.shard_id, %error, "shard is not available");
                }
                Err(error) => return Err(error),
            }
        }
        self.reload_placements().await
    }

    /// Keeps the directory up to date until the last router is dropped. Every
    /// shard is looked after on its own, so a slow one does not hold up others.
    pub fn spawn_maintenance(&self) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        for index in 0..self.inner.shards.len() {
            let router = Arc::downgrade(&self.inner);
            runtime.spawn(maintain(router, index));
        }
    }

    /// One round of maintenance for one shard. If another instance is entering
    /// accounts, this waits for it, so afterwards all that were there are entered.
    pub async fn maintain_shard(&self, shard: &Arc<Shard>) -> DirectoryResult<()> {
        self.maintain_once(shard, true).await
    }

    async fn maintain_once(&self, shard: &Arc<Shard>, wait: bool) -> DirectoryResult<()> {
        self.prepare(shard).await?;
        self.reload_placements().await?;
        self.sync_accounts(shard, wait).await?;
        self.settle_reservations(shard).await?;
        self.forget_erased_names(shard).await
    }

    /// Where this shard keeps the name of somebody whose account is on another
    /// one, the name goes once that account is erased. This compares the state
    /// instead of following the changes, so it does not matter which shard was
    /// stopped at the time, or that an old name arrives later.
    async fn forget_erased_names(&self, shard: &Shard) -> DirectoryResult<()> {
        if self.only_shard().is_some() {
            return Ok(());
        }
        let named: Vec<i32> = within(DIRECTORY_TIMEOUT, async {
            let client = shard.database.pool.get().await.map_err(fault)?;
            client
                .query(
                    "SELECT id FROM users
                     WHERE universe_id = 0 AND username <> 'account ' || id",
                    &[],
                )
                .await
                .map_err(fault)
        })
        .await?
        .iter()
        .map(|row| row.get("id"))
        .collect();
        if named.is_empty() {
            return Ok(());
        }
        for other in self.shards() {
            // One that does not answer reports that itself; it is asked again in
            // the next round.
            if other.shard_id == shard.shard_id || self.ready(other).await.is_err() {
                continue;
            }
            let erased = within(DIRECTORY_TIMEOUT, async {
                let client = other.database.pool.get().await.map_err(fault)?;
                client
                    .query(
                        "SELECT id FROM users
                         WHERE id = ANY($1) AND universe_id > 0
                           AND privacy_erased_at IS NOT NULL",
                        &[&named],
                    )
                    .await
                    .map_err(fault)
            })
            .await;
            let Ok(erased) = erased else {
                other.suspect().await;
                continue;
            };
            let erased: Vec<i32> = erased.iter().map(|row| row.get("id")).collect();
            if erased.is_empty() {
                continue;
            }
            within(DIRECTORY_TIMEOUT, async {
                let client = shard.database.pool.get().await.map_err(fault)?;
                // No player can choose a name with a space.
                client
                    .execute(
                        "UPDATE users SET username = 'account ' || id
                         WHERE universe_id = 0 AND id = ANY($1)",
                        &[&erased],
                    )
                    .await
                    .map_err(fault)
            })
            .await?;
        }
        Ok(())
    }

    // ----- Where things are ------------------------------------------------

    /// The shard of a universe, taken from a verified token. `None` if there is
    /// no such universe.
    pub async fn shard_of_universe(&self, universe_id: i64) -> DirectoryResult<Option<Arc<Shard>>> {
        if let Some(only) = self.only_shard() {
            return Ok(Some(only.clone()));
        }
        let mut place = self.remembered(universe_id);
        if place.is_none() || self.placements_age() > PLACEMENTS_FRESH {
            let reloaded = self.reload_placements_if_due().await;
            place = self.remembered(universe_id);
            if place.is_none() {
                reloaded?;
                // Perhaps a universe that was created a moment ago.
                self.prepare_all_if_due().await;
                place = self.remembered(universe_id);
            }
        }
        if place.as_ref().is_some_and(|place| place.moving) {
            place = self.place_while_moving(universe_id).await?;
        }
        let Some(place) = place else {
            return Ok(None);
        };
        if place.closed {
            return Err(DirectoryError::Moving);
        }
        let shard = self.shard(&place.shard_id).ok_or_else(|| {
            DirectoryError::Unavailable(format!("shard {} is not configured here", place.shard_id))
        })?;
        self.ready(shard).await?;
        Ok(Some(shard.clone()))
    }

    /// The same, asking the directory first. For a change that was wanted a while
    /// ago: the universe may have moved since.
    pub async fn shard_of_universe_now(
        &self,
        universe_id: i64,
    ) -> DirectoryResult<Option<Arc<Shard>>> {
        if self.only_shard().is_none() {
            self.reload_placements().await?;
        }
        self.shard_of_universe(universe_id).await
    }

    /// The last known name of that shard, also while it does not answer.
    pub fn last_shard_of_universe(&self, universe_id: i64) -> Option<String> {
        match self.only_shard() {
            Some(only) => Some(only.shard_id.clone()),
            None => self.remembered(universe_id).map(|place| place.shard_id),
        }
    }

    /// The shard to ask for an account with this address. An unknown address
    /// gets a shard as well, always the same one: whoever tries it sees what
    /// they would see for an account there, also while that shard is stopped.
    pub async fn shard_of_email(&self, email: &str) -> DirectoryResult<Arc<Shard>> {
        if let Some(only) = self.only_shard() {
            return Ok(only.clone());
        }
        let digest = self.email_hmac(&normalize_account_email(email));
        let universe_id = within(DIRECTORY_TIMEOUT, async {
            let client = self.inner.directory.pool.get().await.map_err(fault)?;
            client
                .query_opt(
                    "SELECT universe_id FROM (
                        SELECT universe_id, 0 AS preference FROM directory_accounts
                        WHERE email_hmac = $1
                        UNION ALL
                        SELECT universe_id, 1 FROM directory_email_claims
                        WHERE email_hmac = $1 AND expires_at > now()
                     ) AS known
                     ORDER BY preference LIMIT 1",
                    &[&digest.as_slice()],
                )
                .await
                .map_err(fault)
        })
        .await?
        .map(|row| row.get::<_, i64>("universe_id"));
        if let Some(universe_id) = universe_id {
            if let Some(shard) = self.shard_of_universe(universe_id).await? {
                return Ok(shard);
            }
        }
        let number = u64::from_be_bytes(digest[..8].try_into().expect("eight bytes"));
        let index = (number % self.shards().len() as u64) as usize;
        let shard = self.shards()[index].clone();
        self.ready(&shard).await?;
        Ok(shard)
    }

    /// The shard that knows a secret, such as an emailed link. Shards are asked
    /// at the same time. If none knows it while one does not answer, nobody can
    /// tell whether it is valid.
    pub async fn shard_that<F, Fut>(&self, knows: F) -> DirectoryResult<Option<Arc<Shard>>>
    where
        F: Fn(Database) -> Fut,
        Fut: std::future::Future<Output = Result<bool, String>> + Send + 'static,
    {
        if let Some(only) = self.only_shard() {
            return Ok(Some(only.clone()));
        }
        let mut questions = tokio::task::JoinSet::new();
        for (index, shard) in self.shards().iter().enumerate() {
            let question = knows(shard.database.clone());
            let (router, shard) = (self.clone(), shard.clone());
            questions.spawn(async move {
                let answer = async {
                    router.ready(&shard).await?;
                    within(DIRECTORY_TIMEOUT, async {
                        question.await.map_err(DirectoryError::Unavailable)
                    })
                    .await
                }
                .await;
                if answer.is_err() {
                    shard.suspect().await;
                }
                (index, answer)
            });
        }
        let mut failure = None;
        while let Some(answer) = questions.join_next().await {
            match answer {
                Ok((index, Ok(true))) => return Ok(Some(self.shards()[index].clone())),
                Ok((_, Ok(false))) => {}
                Ok((_, Err(error))) => failure = Some(error),
                Err(error) => failure = Some(DirectoryError::Unavailable(error.to_string())),
            }
        }
        failure.map_or(Ok(None), Err)
    }

    /// Whether the directory answers and no gateway has set it up yet. Then nobody
    /// has an account, and a service that needs the directory has nothing to do.
    /// An error means that nobody knows.
    pub async fn awaits_first_gateway(&self) -> DirectoryResult<bool> {
        if self.only_shard().is_some() || self.inner.email_key.is_some() {
            return Ok(false);
        }
        within(DIRECTORY_TIMEOUT, async {
            let client = self.inner.directory.pool.get().await.map_err(fault)?;
            let row = client
                .query_one("SELECT EXISTS (SELECT 1 FROM directory_identity)", &[])
                .await
                .map_err(fault)?;
            Ok(!row.get::<_, bool>(0))
        })
        .await
    }

    /// Whether the shard may be used now: it answers, and it is the database
    /// that the directory means.
    pub async fn usable(&self, shard: &Arc<Shard>) -> DirectoryResult<()> {
        if self.only_shard().is_some() {
            return shard.admit().await;
        }
        self.ready(shard).await
    }

    async fn ready(&self, shard: &Arc<Shard>) -> DirectoryResult<()> {
        shard.admit().await?;
        match shard.readiness() {
            Readiness::Ready => Ok(()),
            Readiness::Pending => self.prepare(shard).await,
            Readiness::Refused => Err(DirectoryError::Refused(format!(
                "shard {} contradicts the directory, see the log",
                shard.shard_id
            ))),
        }
    }

    /// Old knowledge would send a player to the shard that the universe has
    /// left, so this waits for the directory.
    async fn place_while_moving(&self, universe_id: i64) -> DirectoryResult<Option<Place>> {
        if self.placements_age() > MOVING_FRESH {
            let mut last = self.inner.reload.lock().await;
            if self.placements_age() > MOVING_FRESH {
                self.reload_placements().await?;
                *last = Some(Instant::now());
            }
        }
        Ok(self.remembered(universe_id))
    }

    fn remembered(&self, universe_id: i64) -> Option<Place> {
        read(&self.inner.placements)
            .as_ref()
            .and_then(|placements| placements.shard_of.get(&universe_id).cloned())
    }

    fn placements_age(&self) -> Duration {
        read(&self.inner.placements)
            .as_ref()
            .map_or(Duration::MAX, |placements| placements.loaded_at.elapsed())
    }

    /// Asks the directory again, unless somebody else is or just did. Whoever
    /// knows the place already does not wait for a directory that is stopped.
    async fn reload_placements_if_due(&self) -> DirectoryResult<()> {
        let known = self.placements_age() < Duration::MAX;
        let mut last = if known {
            match self.inner.reload.try_lock() {
                Ok(last) => last,
                Err(_) => return Ok(()),
            }
        } else {
            self.inner.reload.lock().await
        };
        if self.placements_age() < Duration::MAX
            && last.is_some_and(|last| last.elapsed() < RELOAD_PAUSE)
        {
            return Ok(());
        }
        let result = self.reload_placements().await;
        *last = Some(Instant::now());
        if let (Err(error), true) = (&result, known) {
            tracing::warn!(%error, "directory unavailable, using the known places of universes");
            return Ok(());
        }
        result
    }

    async fn reload_placements(&self) -> DirectoryResult<()> {
        let rows = within(DIRECTORY_TIMEOUT, async {
            let client = self.inner.directory.pool.get().await.map_err(fault)?;
            client
                .query(
                    "SELECT universe_id, shard_id, move_id IS NOT NULL AS moving, closed_for_move
                     FROM directory_universes",
                    &[],
                )
                .await
                .map_err(fault)
        })
        .await?;
        let shard_of = rows
            .iter()
            .map(|row| {
                let place = Place {
                    shard_id: row.get("shard_id"),
                    moving: row.get("moving"),
                    closed: row.get("closed_for_move"),
                };
                (row.get("universe_id"), place)
            })
            .collect();
        *self
            .inner
            .placements
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Placements {
            shard_of,
            loaded_at: Instant::now(),
        });
        Ok(())
    }

    async fn prepare_all_if_due(&self) {
        let mut last = self.inner.preparing.lock().await;
        if last.is_some_and(|last| last.elapsed() < RELOAD_PAUSE) {
            return;
        }
        for shard in self.shards() {
            if let Err(error) = self.prepare(shard).await {
                tracing::warn!(shard_id = %shard.shard_id, %error, "shard is not available");
            }
        }
        if let Err(error) = self.reload_placements().await {
            tracing::warn!(%error, "directory unavailable");
        }
        *last = Some(Instant::now());
    }

    // ----- Setting up ------------------------------------------------------

    /// Enters every configured shard into the directory, in their order, so
    /// that the first keeps its universe ids even if it is stopped right now.
    async fn registered(&self) -> DirectoryResult<Arc<Registered>> {
        let mut registered = self.inner.registered.lock().await;
        if let Some(registered) = registered.as_ref() {
            return Ok(registered.clone());
        }
        if self.inner.email_key.is_none() {
            let entry = within(DIRECTORY_TIMEOUT, self.read_registered()).await?;
            // A shard that was added is entered soon; look again until then.
            if self
                .shards()
                .iter()
                .all(|shard| entry.ordinals.contains_key(&shard.shard_id))
            {
                *registered = Some(entry.clone());
            }
            return Ok(entry);
        }
        let key_check = self.key_check();
        let known: Option<Vec<u8>> = within(DIRECTORY_TIMEOUT, async {
            let client = self.inner.directory.pool.get().await.map_err(fault)?;
            let row = client
                .query_opt("SELECT email_key_check FROM directory_identity", &[])
                .await
                .map_err(fault)?;
            Ok(row.map(|row| row.get("email_key_check")))
        })
        .await?;
        // Another instance that still enters accounts under the old key holds it
        // until its batch is through, which has a limit of its own.
        let limit = match known {
            Some(known) if known != key_check.as_slice() => SYNC_TIMEOUT,
            _ => DIRECTORY_TIMEOUT,
        };
        let entry = within(limit, async {
            let mut client = self.inner.directory.pool.get().await.map_err(fault)?;
            let transaction = client.transaction().await.map_err(fault)?;
            transaction
                .execute(
                    "SELECT pg_advisory_xact_lock(hashtextextended('universus:directory', 0))",
                    &[],
                )
                .await
                .map_err(fault)?;
            transaction
                .execute(
                    "INSERT INTO directory_identity (email_key_check) VALUES ($1)
                     ON CONFLICT (singleton) DO NOTHING",
                    &[&key_check.as_slice()],
                )
                .await
                .map_err(fault)?;
            let changed = transaction
                .execute(
                    "UPDATE directory_identity SET email_key_check = $1
                     WHERE email_key_check <> $1",
                    &[&key_check.as_slice()],
                )
                .await
                .map_err(fault)?;
            if changed > 0 {
                tracing::warn!("the key of the directory changed, every account is entered again");
                transaction
                    .execute("UPDATE directory_shards SET synced_at = NULL", &[])
                    .await
                    .map_err(fault)?;
            }
            for shard in self.shards() {
                transaction
                    .execute(
                        "INSERT INTO directory_shards (shard_id, ordinal)
                         SELECT $1, COALESCE(MAX(ordinal) + 1, 0) FROM directory_shards
                         ON CONFLICT (shard_id) DO NOTHING",
                        &[&shard.shard_id],
                    )
                    .await
                    .map_err(fault)?;
            }
            if self.only_shard().is_some() {
                // With one shard, names are not reserved here. A later start
                // with several has to enter every account again before it can
                // rely on the directory.
                transaction
                    .execute(
                        "UPDATE directory_shards SET synced_at = NULL WHERE synced_at IS NOT NULL",
                        &[],
                    )
                    .await
                    .map_err(fault)?;
            }
            let directory_id = transaction
                .query_one(
                    "SELECT directory_id::TEXT AS directory_id FROM directory_identity",
                    &[],
                )
                .await
                .map_err(fault)?
                .get("directory_id");
            let ordinals = transaction
                .query("SELECT shard_id, ordinal FROM directory_shards", &[])
                .await
                .map_err(fault)?
                .iter()
                .map(|row| (row.get("shard_id"), row.get("ordinal")))
                .collect();
            transaction.commit().await.map_err(fault)?;
            Ok(Arc::new(Registered {
                directory_id,
                ordinals,
            }))
        })
        .await?;
        *registered = Some(entry.clone());
        Ok(entry)
    }

    async fn read_registered(&self) -> DirectoryResult<Arc<Registered>> {
        let client = self.inner.directory.pool.get().await.map_err(fault)?;
        let directory_id = client
            .query_opt(
                "SELECT directory_id::TEXT AS directory_id FROM directory_identity",
                &[],
            )
            .await
            .map_err(fault)?
            .ok_or_else(|| {
                DirectoryError::Unavailable("no gateway has set up the directory yet".to_string())
            })?
            .get("directory_id");
        let ordinals: HashMap<String, i32> = client
            .query("SELECT shard_id, ordinal FROM directory_shards", &[])
            .await
            .map_err(fault)?
            .iter()
            .map(|row| (row.get("shard_id"), row.get("ordinal")))
            .collect();
        Ok(Arc::new(Registered {
            directory_id,
            ordinals,
        }))
    }

    /// The check of a service that only reads: the gateway has bound the shard.
    async fn recognise(&self, shard: &Shard, registered: &Registered) -> DirectoryResult<()> {
        if !registered.ordinals.contains_key(&shard.shard_id) {
            return Err(DirectoryError::Unavailable(format!(
                "no gateway has entered shard {} into the directory yet",
                shard.shard_id
            )));
        }
        let client = shard.database.pool.get().await.map_err(fault)?;
        let row = client
            .query_opt(
                "SELECT shard_id, directory_id::TEXT AS directory_id FROM shard_registration",
                &[],
            )
            .await
            .map_err(fault)?
            .ok_or_else(|| {
                DirectoryError::Unavailable(format!(
                    "no gateway has set up shard {} yet",
                    shard.shard_id
                ))
            })?;
        let recorded: String = row.get("shard_id");
        if recorded != shard.shard_id {
            return Err(DirectoryError::Refused(format!(
                "the database configured as shard {} is shard {recorded}",
                shard.shard_id
            )));
        }
        // A single database that becomes the first of several changes this.
        if row.get::<_, String>("directory_id") != registered.directory_id {
            return Err(DirectoryError::Unavailable(format!(
                "shard {} belongs to another directory",
                shard.shard_id
            )));
        }
        Ok(())
    }

    /// Makes sure that a database is the shard it is configured as, and enters
    /// its universes.
    async fn prepare(&self, shard: &Arc<Shard>) -> DirectoryResult<()> {
        if shard.readiness() == Readiness::Refused {
            return Err(DirectoryError::Refused(format!(
                "shard {} contradicts the directory, see the log",
                shard.shard_id
            )));
        }
        let registered = self.registered().await?;
        shard.admit().await?;
        let result = within(PREPARE_TIMEOUT, async {
            if self.inner.email_key.is_none() {
                return self.recognise(shard, &registered).await;
            }
            self.bind(shard, &registered).await?;
            self.place_universes(shard, &registered).await?;
            self.give_numbers(shard, &registered).await
        })
        .await;
        match &result {
            Ok(()) => *lock(&shard.readiness) = Readiness::Ready,
            Err(DirectoryError::Refused(error)) => {
                tracing::error!(shard_id = %shard.shard_id, %error, "shard refused");
                *lock(&shard.readiness) = Readiness::Refused;
            }
            Err(DirectoryError::Unavailable(_) | DirectoryError::Moving) => shard.suspect().await,
        }
        result
    }

    async fn bind(&self, shard: &Shard, registered: &Registered) -> DirectoryResult<()> {
        let embedded = self.inner.embedded && self.is_first(shard);
        let mut client = shard.database.pool.get().await.map_err(fault)?;
        let transaction = client.transaction().await.map_err(fault)?;
        transaction
            .execute(
                "INSERT INTO shard_registration (shard_id, directory_id, embedded)
                 VALUES ($1, $2::TEXT::UUID, $3)
                 ON CONFLICT (singleton) DO NOTHING",
                &[&shard.shard_id, &registered.directory_id, &embedded],
            )
            .await
            .map_err(fault)?;
        let row = transaction
            .query_one(
                "SELECT shard_id, directory_id::TEXT AS directory_id, embedded
                 FROM shard_registration FOR UPDATE",
                &[],
            )
            .await
            .map_err(fault)?;
        let recorded: String = row.get("shard_id");
        if recorded != shard.shard_id {
            return Err(DirectoryError::Refused(format!(
                "the database configured as shard {} is shard {recorded}",
                shard.shard_id
            )));
        }
        if row.get::<_, String>("directory_id") != registered.directory_id {
            // The one change that is expected: a single database becomes the
            // first of several shards and gets a directory of its own.
            if !row.get::<_, bool>("embedded") || embedded {
                return Err(DirectoryError::Refused(format!(
                    "shard {} belongs to another directory",
                    shard.shard_id
                )));
            }
            transaction
                .execute(
                    "UPDATE shard_registration
                     SET directory_id = $1::TEXT::UUID, embedded = FALSE, registered_at = now()",
                    &[&registered.directory_id],
                )
                .await
                .map_err(fault)?;
        }
        transaction.commit().await.map_err(fault)
    }

    async fn place_universes(&self, shard: &Shard, registered: &Registered) -> DirectoryResult<()> {
        let ordinal = registered
            .ordinals
            .get(&shard.shard_id)
            .copied()
            .ok_or_else(|| DirectoryError::Refused("shard without a number".to_string()))?;
        let range_start = i64::from(ordinal) * UNIVERSES_PER_SHARD;
        let universes = universe_ids(shard).await?;
        for universe_id in universes {
            let Some(holder) = self.place(universe_id, &shard.shard_id).await? else {
                // Whoever moves it says where it is.
                continue;
            };
            // It may also have left since the list was read.
            if holder == shard.shard_id || !universe_ids(shard).await?.contains(&universe_id) {
                continue;
            }
            // Every new database comes with universe 1. While it is untouched it
            // can simply take an id of its own.
            let own_id = range_start + universe_id;
            if range_start > 0 && universe_id < UNIVERSES_PER_SHARD {
                renumber_untouched_universe(shard, universe_id, own_id, ordinal).await?;
                self.place(own_id, &shard.shard_id).await?;
            } else {
                return Err(DirectoryError::Refused(format!(
                    "universe {universe_id} of shard {} is on shard {holder}",
                    shard.shard_id
                )));
            }
        }
        if range_start > 0 {
            let client = shard.database.pool.get().await.map_err(fault)?;
            client
                .execute("SELECT raise_universe_ids($1)", &[&range_start])
                .await
                .map_err(fault)?;
        }
        Ok(())
    }

    /// Enters a universe that was created just now, so that everybody finds it at
    /// once. Its number is from the range of its shard, so nobody else has it.
    pub async fn enter_new_universe(
        &self,
        universe_id: i64,
        shard_id: &str,
    ) -> DirectoryResult<()> {
        if self.only_shard().is_some() {
            return Ok(());
        }
        within(DIRECTORY_TIMEOUT, self.place(universe_id, shard_id)).await?;
        self.reload_placements().await
    }

    /// Returns the shard that has the universe, or nothing while it is moving.
    async fn place(&self, universe_id: i64, shard_id: &str) -> DirectoryResult<Option<String>> {
        let client = self.inner.directory.pool.get().await.map_err(fault)?;
        client
            .execute(
                "INSERT INTO directory_universes (universe_id, shard_id) VALUES ($1, $2)
                 ON CONFLICT (universe_id) DO NOTHING",
                &[&universe_id, &shard_id],
            )
            .await
            .map_err(fault)?;
        Ok(client
            .query_one(
                "SELECT CASE WHEN move_id IS NULL THEN shard_id END AS holder
                 FROM directory_universes WHERE universe_id = $1",
                &[&universe_id],
            )
            .await
            .map_err(fault)?
            .get("holder"))
    }

    // ----- Names and addresses ---------------------------------------------

    /// Holds a name and an address for a new account in the given universe. Of
    /// several callers with the same name or address, one succeeds. Only for
    /// several shards; a single one keeps names unique itself.
    pub async fn reserve_account(
        &self,
        username: &str,
        email: &str,
        universe_id: i64,
    ) -> Result<AccountReservation, ReservationError> {
        let username = normalized_username(username);
        let digest = self.email_hmac(&normalize_account_email(email));
        let token = random_token();
        let reserved = within(DIRECTORY_TIMEOUT, async {
            let mut client = self.inner.directory.pool.get().await.map_err(fault)?;
            let transaction = client.transaction().await.map_err(fault)?;
            self.require_current_key(&transaction).await?;
            let incomplete = transaction
                .query_opt(
                    "SELECT shard_id FROM directory_shards WHERE synced_at IS NULL LIMIT 1",
                    &[],
                )
                .await
                .map_err(fault)?;
            if let Some(row) = incomplete {
                return Err(DirectoryError::Unavailable(format!(
                    "the accounts of shard {} are not in the directory yet",
                    row.get::<_, String>("shard_id")
                )));
            }
            lock_email(&transaction, &digest).await?;
            let row = transaction
                .query_opt(
                    "INSERT INTO directory_accounts
                        (username_normalized, email_hmac, universe_id, reservation)
                     SELECT $1, $2, $3, $4
                     WHERE NOT EXISTS (
                        SELECT 1 FROM directory_email_claims
                        WHERE email_hmac = $2 AND expires_at > now())
                     ON CONFLICT DO NOTHING
                     RETURNING id",
                    &[&username, &digest.as_slice(), &universe_id, &token],
                )
                .await
                .map_err(fault)?;
            transaction.commit().await.map_err(fault)?;
            Ok(row.map(|row| row.get::<_, i64>("id")))
        })
        .await
        .map_err(|error| ReservationError::Unavailable(error.to_string()))?;
        reserved
            .map(|id| AccountReservation { id, token })
            .ok_or(ReservationError::Taken)
    }

    /// The account exists. If this fails, the next [`Self::sync_shard`] does it.
    pub async fn confirm_account(
        &self,
        reservation: &AccountReservation,
        user_id: i32,
    ) -> DirectoryResult<()> {
        within(DIRECTORY_TIMEOUT, async {
            let client = self.inner.directory.pool.get().await.map_err(fault)?;
            client
                .execute(
                    "UPDATE directory_accounts SET user_id = $3, reservation = NULL
                     WHERE id = $1 AND reservation = $2",
                    &[&reservation.id, &reservation.token, &user_id],
                )
                .await
                .map_err(fault)?;
            Ok(())
        })
        .await
    }

    /// The account was certainly not created.
    pub async fn release_account(&self, reservation: &AccountReservation) -> DirectoryResult<()> {
        within(DIRECTORY_TIMEOUT, async {
            let client = self.inner.directory.pool.get().await.map_err(fault)?;
            client
                .execute(
                    "DELETE FROM directory_accounts WHERE id = $1 AND reservation = $2",
                    &[&reservation.id, &reservation.token],
                )
                .await
                .map_err(fault)?;
            Ok(())
        })
        .await
    }

    /// Holds an address for the account that is about to move to it. `false` if
    /// it belongs to somebody else.
    pub async fn claim_email(
        &self,
        universe_id: i64,
        user_id: i32,
        email: &str,
    ) -> DirectoryResult<bool> {
        let digest = self.email_hmac(&normalize_account_email(email));
        within(DIRECTORY_TIMEOUT, async {
            let mut client = self.inner.directory.pool.get().await.map_err(fault)?;
            let transaction = client.transaction().await.map_err(fault)?;
            self.require_current_key(&transaction).await?;
            lock_email(&transaction, &digest).await?;
            let taken: bool = transaction
                .query_one(
                    "SELECT EXISTS (
                        SELECT 1 FROM directory_accounts
                        WHERE email_hmac = $1
                          AND (universe_id, user_id) IS DISTINCT FROM ($2::BIGINT, $3::INTEGER)
                     ) OR EXISTS (
                        SELECT 1 FROM directory_email_claims
                        WHERE email_hmac = $1 AND expires_at > now()
                          AND (universe_id, user_id) IS DISTINCT FROM ($2::BIGINT, $3::INTEGER)
                     ) AS taken",
                    &[&digest.as_slice(), &universe_id, &user_id],
                )
                .await
                .map_err(fault)?
                .get("taken");
            if !taken {
                transaction
                    .execute(
                        "INSERT INTO directory_email_claims AS claim
                            (email_hmac, universe_id, user_id, purpose, expires_at)
                         VALUES ($1, $2, $3, 'change',
                                 now() + ($4::BIGINT * interval '1 second'))
                         ON CONFLICT (email_hmac) DO UPDATE
                         SET universe_id = EXCLUDED.universe_id, user_id = EXCLUDED.user_id,
                             purpose = EXCLUDED.purpose,
                             expires_at = GREATEST(claim.expires_at, EXCLUDED.expires_at)",
                        &[
                            &digest.as_slice(),
                            &universe_id,
                            &user_id,
                            &EMAIL_CHANGE_CLAIM_SECONDS,
                        ],
                    )
                    .await
                    .map_err(fault)?;
            }
            transaction.commit().await.map_err(fault)?;
            Ok(!taken)
        })
        .await
    }

    /// Brings the entries of changed, new and removed accounts up to date, unless
    /// another instance is doing that right now.
    pub async fn sync_shard(&self, shard: &Arc<Shard>) -> DirectoryResult<()> {
        self.sync_accounts(shard, false).await
    }

    async fn sync_accounts(&self, shard: &Arc<Shard>, wait: bool) -> DirectoryResult<()> {
        self.ready(shard).await?;
        loop {
            let more = within(SYNC_TIMEOUT, self.sync_batch(shard, wait)).await;
            match more {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(error) => {
                    shard.suspect().await;
                    return Err(error);
                }
            }
        }
    }

    /// The lock makes one instance at a time read accounts and write entries,
    /// so an older reading can never overwrite a newer one.
    async fn sync_batch(&self, shard: &Shard, wait: bool) -> DirectoryResult<bool> {
        let mut client = self.inner.directory.pool.get().await.map_err(fault)?;
        let mut transaction = client.transaction().await.map_err(fault)?;
        if wait {
            transaction
                .execute(
                    "SELECT pg_advisory_xact_lock(
                        hashtextextended('universus:directory-sync:' || $1::TEXT, 0))",
                    &[&shard.shard_id],
                )
                .await
                .map_err(fault)?;
        }
        // A transaction gets a lock that it already holds.
        let locked: bool = transaction
            .query_one(
                "SELECT pg_try_advisory_xact_lock(
                    hashtextextended('universus:directory-sync:' || $1::TEXT, 0)) AS locked",
                &[&shard.shard_id],
            )
            .await
            .map_err(fault)?
            .get("locked");
        if !locked {
            return Ok(false);
        }
        self.require_current_key(&transaction).await?;
        let synced: bool = transaction
            .query_one(
                "SELECT synced_at IS NOT NULL AS synced FROM directory_shards WHERE shard_id = $1",
                &[&shard.shard_id],
            )
            .await
            .map_err(fault)?
            .get("synced");
        let game = shard.database.pool.get().await.map_err(fault)?;
        let several = self.only_shard().is_none();
        if synced || !several {
            shard.requeued.store(false, Ordering::Release);
        } else if !shard.requeued.load(Ordering::Acquire) {
            // This directory has not seen all accounts, whatever an earlier one
            // had. The row that is there already is due as well.
            game.execute(
                "INSERT INTO directory_sync_queue (user_id)
                 SELECT id FROM users WHERE universe_id > 0
                 ON CONFLICT (user_id) DO UPDATE SET next_attempt_at = now()",
                &[],
            )
            .await
            .map_err(fault)?;
            shard.requeued.store(true, Ordering::Release);
        }

        let rows = game
            .query(
                "SELECT queue.user_id, queue.version, users.universe_id,
                        LOWER(BTRIM(users.username)) AS username,
                        LOWER(BTRIM(users.email)) AS email,
                        ARRAY(SELECT LOWER(BTRIM(token.target_email))
                              FROM auth_action_tokens AS token
                              WHERE token.user_id = users.id
                                AND token.purpose = 'email_change_undo'
                                AND token.consumed_at IS NULL AND token.revoked_at IS NULL
                                AND token.expires_at > now()
                              ORDER BY token.expires_at) AS undo_emails,
                        ARRAY(SELECT EXTRACT(EPOCH FROM token.expires_at)::BIGINT
                              FROM auth_action_tokens AS token
                              WHERE token.user_id = users.id
                                AND token.purpose = 'email_change_undo'
                                AND token.consumed_at IS NULL AND token.revoked_at IS NULL
                                AND token.expires_at > now()
                              ORDER BY token.expires_at) AS undo_until
                 FROM directory_sync_queue AS queue
                 LEFT JOIN users ON users.id = queue.user_id
                 WHERE queue.next_attempt_at <= now()
                 ORDER BY queue.user_id
                 LIMIT $1",
                &[&SYNC_BATCH],
            )
            .await
            .map_err(fault)?;
        let more = rows.len() as i64 == SYNC_BATCH;
        let accounts: Vec<ChangedAccount> = rows.iter().map(|row| self.changed(row)).collect();

        // New accounts, the usual case, in one statement.
        let present: Vec<&ChangedAccount> = accounts
            .iter()
            .filter(|account| account.entry.is_some())
            .collect();
        let entries = || present.iter().filter_map(|account| account.entry.as_ref());
        let usernames: Vec<&str> = entries().map(|entry| entry.username.as_str()).collect();
        let digests: Vec<&[u8]> = entries().map(|entry| entry.email_hmac.as_slice()).collect();
        let universes: Vec<i64> = entries().map(|entry| entry.universe_id).collect();
        let user_ids: Vec<i32> = present.iter().map(|account| account.user_id).collect();
        let inserted: HashSet<i32> = transaction
            .query(
                "INSERT INTO directory_accounts
                    (username_normalized, email_hmac, universe_id, user_id)
                 SELECT changed.username, changed.email_hmac, changed.universe_id, changed.user_id
                 FROM unnest($1::TEXT[], $2::BYTEA[], $3::BIGINT[], $4::INTEGER[])
                      AS changed (username, email_hmac, universe_id, user_id)
                 JOIN directory_universes AS place
                   ON place.universe_id = changed.universe_id AND place.shard_id = $5
                 ORDER BY changed.user_id
                 ON CONFLICT DO NOTHING
                 RETURNING user_id",
                &[&usernames, &digests, &universes, &user_ids, &shard.shard_id],
            )
            .await
            .map_err(fault)?
            .iter()
            .map(|row| row.get("user_id"))
            .collect();

        let (mut done_ids, mut done_versions) = (Vec::new(), Vec::new());
        let mut conflicts = Vec::new();
        for account in &accounts {
            let is_new = inserted.contains(&account.user_id);
            if is_new
                && account
                    .entry
                    .as_ref()
                    .is_some_and(|entry| entry.undo.is_empty())
            {
                // Entered above, and there is nothing to add. The first round
                // after an upgrade has every account there is.
                done_ids.push(account.user_id);
                done_versions.push(account.version);
                continue;
            }
            let savepoint = transaction.transaction().await.map_err(fault)?;
            match sync_account(&savepoint, shard, account, is_new).await {
                Ok(()) => {
                    savepoint.commit().await.map_err(fault)?;
                    done_ids.push(account.user_id);
                    done_versions.push(account.version);
                }
                Err(SyncFault::Conflict(reason)) => {
                    savepoint.rollback().await.map_err(fault)?;
                    tracing::error!(
                        shard_id = %shard.shard_id, user_id = account.user_id, reason,
                        "account cannot be entered into the directory"
                    );
                    conflicts.push((account, reason));
                }
                Err(SyncFault::Database(error)) => return Err(fault(error)),
            }
        }
        if !more && several {
            transaction
                .execute(
                    "UPDATE directory_shards SET synced_at = now()
                     WHERE shard_id = $1 AND synced_at IS NULL",
                    &[&shard.shard_id],
                )
                .await
                .map_err(fault)?;
        }
        transaction.commit().await.map_err(fault)?;

        // An account that changed again meanwhile has a newer version and stays.
        game.execute(
            "DELETE FROM directory_sync_queue AS queue
             USING unnest($1::INTEGER[], $2::BIGINT[]) AS done (user_id, version)
             WHERE queue.user_id = done.user_id AND queue.version = done.version",
            &[&done_ids, &done_versions],
        )
        .await
        .map_err(fault)?;
        for (account, reason) in conflicts {
            game.execute(
                "UPDATE directory_sync_queue
                 SET attempts = attempts + 1, last_error = $3,
                     next_attempt_at = now()
                         + LEAST(3600, 30 * (1 << LEAST(attempts, 7))) * interval '1 second'
                 WHERE user_id = $1 AND version = $2",
                &[&account.user_id, &account.version, &reason],
            )
            .await
            .map_err(fault)?;
        }
        Ok(more)
    }

    /// Ends reservations whose registration was cut off: confirmed if the
    /// account exists, removed if it does not. While the shard is stopped
    /// nobody can tell, so they stay.
    pub async fn settle_reservations(&self, shard: &Arc<Shard>) -> DirectoryResult<()> {
        let abandoned = within(DIRECTORY_TIMEOUT, async {
            let client = self.inner.directory.pool.get().await.map_err(fault)?;
            client
                .execute(
                    "DELETE FROM directory_email_claims WHERE expires_at <= now()",
                    &[],
                )
                .await
                .map_err(fault)?;
            client
                .query(
                    "SELECT account.id, account.reservation, account.username_normalized,
                            account.universe_id
                     FROM directory_accounts AS account
                     JOIN directory_universes AS place USING (universe_id)
                     WHERE account.user_id IS NULL AND place.shard_id = $1
                       AND account.reserved_at < now() - ($2::BIGINT * interval '1 second')
                     ORDER BY account.id LIMIT 500",
                    &[&shard.shard_id, &RESERVATION_SECONDS],
                )
                .await
                .map_err(fault)
        })
        .await?;
        for row in abandoned {
            let reservation = AccountReservation {
                id: row.get("id"),
                token: row.get("reservation"),
            };
            let created = within(DIRECTORY_TIMEOUT, async {
                let client = shard.database.pool.get().await.map_err(fault)?;
                client
                    .query_opt(
                        "SELECT id FROM users
                         WHERE LOWER(BTRIM(username)) = $1 AND universe_id = $2",
                        &[
                            &row.get::<_, String>("username_normalized"),
                            &row.get::<_, i64>("universe_id"),
                        ],
                    )
                    .await
                    .map_err(fault)
            })
            .await?;
            match created {
                Some(user) => {
                    self.confirm_account(&reservation, user.get("id")).await?;
                }
                None => self.release_account(&reservation).await?,
            }
        }
        Ok(())
    }

    fn changed(&self, row: &tokio_postgres::Row) -> ChangedAccount {
        let undo_emails: Vec<String> = row.get("undo_emails");
        let undo_until: Vec<i64> = row.get("undo_until");
        ChangedAccount {
            user_id: row.get("user_id"),
            version: row.get("version"),
            entry: row
                .get::<_, Option<i64>>("universe_id")
                .map(|universe_id| DirectoryEntry {
                    universe_id,
                    username: row.get("username"),
                    email_hmac: self.email_hmac(row.get("email")),
                    undo: undo_emails
                        .iter()
                        .map(|email| self.email_hmac(email))
                        .zip(undo_until)
                        .collect(),
                }),
        }
    }

    async fn require_current_key(&self, transaction: &Transaction<'_>) -> DirectoryResult<()> {
        // Shared, so that a change of the key waits for this transaction.
        let current = transaction
            .query_opt(
                "SELECT 1 FROM directory_identity WHERE email_key_check = $1 FOR SHARE",
                &[&self.key_check().as_slice()],
            )
            .await
            .map_err(fault)?;
        current.map(|_| ()).ok_or_else(|| {
            DirectoryError::Unavailable("another key is in use for the directory".to_string())
        })
    }

    fn email_hmac(&self, normalized_email: &str) -> [u8; 32] {
        self.keyed("email", normalized_email)
    }

    fn key_check(&self) -> [u8; 32] {
        self.keyed("key-check", "")
    }

    fn keyed(&self, domain: &str, value: &str) -> [u8; 32] {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(self.inner.email_key.as_deref().unwrap_or_default())
                .expect("any key fits");
        mac.update(format!("universus-directory:{domain}:{value}").as_bytes());
        mac.finalize().into_bytes().into()
    }
}

struct DirectoryEntry {
    universe_id: i64,
    username: String,
    email_hmac: [u8; 32],
    undo: Vec<([u8; 32], i64)>,
}

struct ChangedAccount {
    user_id: i32,
    version: i64,
    /// `None` if the account was removed.
    entry: Option<DirectoryEntry>,
}

enum SyncFault {
    Conflict(&'static str),
    Database(tokio_postgres::Error),
}

impl From<tokio_postgres::Error> for SyncFault {
    fn from(error: tokio_postgres::Error) -> Self {
        if error.code() == Some(&SqlState::UNIQUE_VIOLATION) {
            Self::Conflict("the name or address is used by another account")
        } else {
            Self::Database(error)
        }
    }
}

async fn sync_account(
    transaction: &Transaction<'_>,
    shard: &Shard,
    account: &ChangedAccount,
    is_new: bool,
) -> Result<(), SyncFault> {
    let Some(entry) = &account.entry else {
        // Only entries of universes on this shard: another shard may have an
        // account with this number.
        transaction
            .execute(
                "DELETE FROM directory_email_claims AS claim USING directory_universes AS place
                 WHERE place.universe_id = claim.universe_id AND place.shard_id = $1
                   AND claim.user_id = $2",
                &[&shard.shard_id, &account.user_id],
            )
            .await?;
        transaction
            .execute(
                "DELETE FROM directory_accounts AS account USING directory_universes AS place
                 WHERE place.universe_id = account.universe_id AND place.shard_id = $1
                   AND account.user_id = $2",
                &[&shard.shard_id, &account.user_id],
            )
            .await?;
        return Ok(());
    };
    if !is_new {
        let placed_here = transaction
            .query_opt(
                "SELECT 1 FROM directory_universes WHERE universe_id = $1 AND shard_id = $2",
                &[&entry.universe_id, &shard.shard_id],
            )
            .await?;
        if placed_here.is_none() {
            return Err(SyncFault::Conflict("its universe is not on this shard"));
        }
        // By shard, not by universe: a merge gives the account another universe
        // of the same shard.
        transaction
            .execute(
                "UPDATE directory_email_claims AS claim SET universe_id = $1
                 FROM directory_universes AS place
                 WHERE place.universe_id = claim.universe_id AND place.shard_id = $3
                   AND claim.user_id = $2 AND claim.universe_id <> $1",
                &[&entry.universe_id, &account.user_id, &shard.shard_id],
            )
            .await?;
        let updated = transaction
            .execute(
                "UPDATE directory_accounts AS account
                 SET universe_id = $1, username_normalized = $3, email_hmac = $4
                 FROM directory_universes AS place
                 WHERE place.universe_id = account.universe_id AND place.shard_id = $5
                   AND account.user_id = $2",
                &[
                    &entry.universe_id,
                    &account.user_id,
                    &entry.username,
                    &entry.email_hmac.as_slice(),
                    &shard.shard_id,
                ],
            )
            .await?;
        if updated == 0 {
            // Its own reservation, if the registration was cut off before it
            // could confirm.
            let confirmed = transaction
                .execute(
                    "UPDATE directory_accounts SET user_id = $2, reservation = NULL
                     WHERE universe_id = $1 AND user_id IS NULL
                       AND username_normalized = $3 AND email_hmac = $4",
                    &[
                        &entry.universe_id,
                        &account.user_id,
                        &entry.username,
                        &entry.email_hmac.as_slice(),
                    ],
                )
                .await?;
            if confirmed == 0 {
                transaction
                    .execute(
                        "INSERT INTO directory_accounts
                            (username_normalized, email_hmac, universe_id, user_id)
                         VALUES ($1, $2, $3, $4)",
                        &[
                            &entry.username,
                            &entry.email_hmac.as_slice(),
                            &entry.universe_id,
                            &account.user_id,
                        ],
                    )
                    .await?;
            }
        }
    }
    // The change is done, and undo links are read again below. A change that is
    // still being carried out keeps its claim.
    transaction
        .execute(
            "DELETE FROM directory_email_claims
             WHERE universe_id = $1 AND user_id = $2 AND (purpose = 'undo' OR email_hmac = $3)",
            &[
                &entry.universe_id,
                &account.user_id,
                &entry.email_hmac.as_slice(),
            ],
        )
        .await?;
    for (digest, until) in &entry.undo {
        transaction
            .execute(
                "INSERT INTO directory_email_claims
                    (email_hmac, universe_id, user_id, purpose, expires_at)
                 VALUES ($1, $2, $3, 'undo', to_timestamp($4::BIGINT))
                 ON CONFLICT (email_hmac) DO UPDATE
                 SET expires_at = GREATEST(directory_email_claims.expires_at, EXCLUDED.expires_at)
                 WHERE directory_email_claims.universe_id = EXCLUDED.universe_id
                   AND directory_email_claims.user_id = EXCLUDED.user_id",
                &[
                    &digest.as_slice(),
                    &entry.universe_id,
                    &account.user_id,
                    until,
                ],
            )
            .await?;
    }
    Ok(())
}

async fn lock_email(transaction: &Transaction<'_>, digest: &[u8]) -> DirectoryResult<()> {
    transaction
        .execute(
            "SELECT pg_advisory_xact_lock(
                hashtextextended('universus:directory-email:' || encode($1::BYTEA, 'hex'), 0))",
            &[&digest],
        )
        .await
        .map_err(fault)?;
    Ok(())
}

async fn universe_ids(shard: &Shard) -> DirectoryResult<Vec<i64>> {
    let client = shard.database.pool.get().await.map_err(fault)?;
    Ok(client
        .query("SELECT id FROM universes WHERE id > 0 ORDER BY id", &[])
        .await
        .map_err(fault)?
        .iter()
        .map(|row| row.get("id"))
        .collect())
}

/// Refused as soon as anything refers to the universe.
async fn renumber_untouched_universe(
    shard: &Shard,
    universe_id: i64,
    own_id: i64,
    ordinal: i32,
) -> DirectoryResult<()> {
    let occupied = || {
        DirectoryError::Refused(format!(
            "universe {universe_id} of shard {} is in use and its id is taken by another shard",
            shard.shard_id
        ))
    };
    let mut client = shard.database.pool.get().await.map_err(fault)?;
    let transaction = client.transaction().await.map_err(fault)?;
    let players = transaction
        .query_opt(
            "SELECT 1 FROM users WHERE universe_id = $1 LIMIT 1",
            &[&universe_id],
        )
        .await
        .map_err(fault)?;
    if players.is_some() {
        return Err(occupied());
    }
    transaction
        .execute(
            "UPDATE universes SET id = $2, name = name || ' ' || $3::TEXT, updated_at = now()
             WHERE id = $1",
            &[&universe_id, &own_id, &(ordinal + 1).to_string()],
        )
        .await
        .map_err(|error| {
            if error.code() == Some(&SqlState::FOREIGN_KEY_VIOLATION) {
                occupied()
            } else {
                fault(error)
            }
        })?;
    transaction.commit().await.map_err(fault)
}

async fn maintain(router: Weak<Inner>, index: usize) {
    let mut failing = false;
    loop {
        let Some(inner) = router.upgrade() else {
            return;
        };
        let router = ShardRouter { inner };
        let shard = router.shards()[index].clone();
        // While another instance enters accounts there is nothing to do here.
        match router.maintain_once(&shard, false).await {
            Ok(()) => failing = false,
            Err(error) if !failing => {
                failing = true;
                tracing::error!(shard_id = %shard.shard_id, %error, "directory maintenance failed");
            }
            Err(_) => {}
        }
        drop((router, shard));
        tokio::time::sleep(MAINTENANCE_INTERVAL).await;
    }
}

/// A pool that gives up on a server that does not answer.
fn bounded_pool(database_url: &str, connections: usize) -> DbResult<Database> {
    let manager = crate::connection::manager(database_url, |config| {
        config
            .connect_timeout(CONNECT_TIMEOUT)
            .keepalives_idle(Duration::from_secs(10))
            .keepalives_interval(Duration::from_secs(5))
            .keepalives_retries(3)
            .tcp_user_timeout(Duration::from_secs(15));
    })
    .map_err(|error| format!("invalid database URL: {error}"))?;
    let pool = Pool::builder(manager)
        .max_size(connections)
        .wait_timeout(Some(DIRECTORY_TIMEOUT))
        .create_timeout(Some(CONNECT_TIMEOUT))
        .recycle_timeout(Some(CONNECT_TIMEOUT))
        .runtime(Runtime::Tokio1)
        .build()
        .map_err(|error| format!("unable to create database pool: {error}"))?;
    let tls = crate::connection::tls(database_url)?;
    Ok(Database { pool, tls })
}

async fn within<T>(
    limit: Duration,
    work: impl std::future::Future<Output = DirectoryResult<T>>,
) -> DirectoryResult<T> {
    tokio::time::timeout(limit, work).await.unwrap_or_else(|_| {
        Err(DirectoryError::Unavailable(
            "a database did not answer in time".to_string(),
        ))
    })
}

fn fault(error: impl std::fmt::Display) -> DirectoryError {
    DirectoryError::Unavailable(error.to_string())
}

/// As the unique index on `users` compares names.
fn normalized_username(username: &str) -> String {
    username.trim().to_lowercase()
}

fn valid_shard_id(shard_id: &str) -> bool {
    (1..=63).contains(&shard_id.len())
        && !shard_id.starts_with('-')
        && shard_id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn random_token() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read<T>(value: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    value.read().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shard(shard_id: &str, database_url: &str) -> ShardConnection {
        ShardConnection {
            shard_id: shard_id.to_string(),
            database_url: database_url.to_string(),
        }
    }

    #[test]
    fn contradicting_settings_are_refused_without_showing_a_url() {
        let refusal = |directory: Option<&str>, shards: &[ShardConnection]| {
            ShardRouter::connect(directory, shards, vec![1; 32])
                .err()
                .expect("refused")
        };
        let one = shard("shard-1", "postgres://u:secret@a/one");
        for (directory, shards) in [
            (None, vec![]),
            (None, vec![shard("Shard 1", "postgres://u:secret@a/one")]),
            (
                None,
                vec![one.clone(), shard("shard-1", "postgres://u:secret@a/two")],
            ),
            (
                None,
                vec![one.clone(), shard("shard-2", "postgres://u:secret@a/one")],
            ),
            (
                None,
                vec![one.clone(), shard("shard-2", "secret not a url")],
            ),
            (
                Some("postgres://u:secret@a/two"),
                vec![one.clone(), shard("shard-2", "postgres://u:secret@a/two")],
            ),
        ] {
            let message = refusal(directory, &shards);
            assert!(!message.contains("secret"), "{message}");
        }
        let router = ShardRouter::connect(None, &[one], vec![1; 32]).unwrap();
        assert!(router.directory_is_embedded() && router.only_shard().is_some());
    }

    #[test]
    fn digests_depend_on_the_key() {
        let router = |key: u8| {
            ShardRouter::connect(None, &[shard("a", "postgres://u@a/one")], vec![key; 32]).unwrap()
        };
        assert_eq!(router(1).email_hmac("a@b.c"), router(1).email_hmac("a@b.c"));
        assert_ne!(router(1).email_hmac("a@b.c"), router(2).email_hmac("a@b.c"));
        assert_ne!(router(1).email_hmac("a@b.c"), router(1).email_hmac("a@b.d"));
    }
}
