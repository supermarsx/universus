//! Draws the pictures of planets and moons that players look at.
//!
//! The gateway puts wanted pictures in the table `planet_images`; this worker
//! draws them one at a time and stores them as WebP. Any number of workers can
//! share the table. A worker only takes orders for its own renderer version, so
//! old and new ones can run side by side during an upgrade.

mod encode;
mod status;

use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use game_planet_visuals::{
    known_archetype, known_body, render_cloud_strip, GlobePhase, PictureKind, PictureSpec,
    RenderExecutionMode, RenderSize, GLOBE_RENDERER_VERSION,
};
use platform_db::{ClaimedPicture, Database, PictureKey, PICTURE_CLAIM_SECONDS};
use tokio::sync::watch;

pub use encode::to_webp;
use encode::to_webp_with_other_bytes;
pub use status::status_router;

pub const SERVICE_NAME: &str = "app-planet-worker";
pub const RENDERER_VERSION: i32 = GLOBE_RENDERER_VERSION as i32;

const CLEAN_EVERY: Duration = Duration::from_secs(600);
/// Far beyond the slowest picture on one thread.
const DRAW_LIMIT: Duration = Duration::from_secs(300);
const PHASES: [GlobePhase; 4] = [
    GlobePhase::Day,
    GlobePhase::Quarter,
    GlobePhase::Crescent,
    GlobePhase::Night,
];

#[derive(Debug, Clone)]
pub struct WorkerSettings {
    /// Threads for one picture.
    pub threads: usize,
    /// Wait after finding nothing to draw.
    pub idle: Duration,
    /// Size of all stored pictures together.
    pub max_bytes: i64,
}

impl WorkerSettings {
    pub fn from_env() -> Result<Self, String> {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let threads = setting("PLANET_WORKER_THREADS", (cores / 2).max(1), 1, 256)?;
        let megabytes = setting("PLANET_IMAGES_MAX_MB", 2_048, 16, 1_048_576)?;
        Ok(Self {
            threads,
            idle: Duration::from_millis(500),
            max_bytes: megabytes as i64 * 1024 * 1024,
        })
    }
}

fn setting(name: &str, default: usize, least: usize, most: usize) -> Result<usize, String> {
    match std::env::var(name) {
        Ok(text) if !text.trim().is_empty() => text
            .trim()
            .parse()
            .ok()
            .filter(|value| (least..=most).contains(value))
            .ok_or_else(|| format!("{name} must be a number from {least} to {most}")),
        _ => Ok(default),
    }
}

/// The picture an order stands for. `None` for one this renderer cannot draw.
pub fn spec_of(key: &PictureKey) -> Option<PictureSpec> {
    let (archetype, parent) = known_body(&key.archetype)?;
    Some(PictureSpec {
        kind: PictureKind::from_key(&key.image)?,
        archetype,
        parent,
        seed: u64::try_from(key.seed).ok()?,
        phase: PHASES.into_iter().find(|phase| phase.key() == key.phase)?,
        development: u8::try_from(key.development).ok()?,
    })
}

pub struct PlanetWorker {
    database: Database,
    settings: WorkerSettings,
    drawn: AtomicI64,
    failed: AtomicI64,
    last_success: AtomicI64,
    last_draw_millis: AtomicI64,
    in_hand: Mutex<Option<ClaimedPicture>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Drawn,
    Failed,
    /// Another worker had taken the picture over.
    Lost,
}

impl PlanetWorker {
    pub fn new(database: Database, settings: WorkerSettings) -> Arc<Self> {
        Arc::new(Self {
            database,
            settings,
            drawn: AtomicI64::new(0),
            failed: AtomicI64::new(0),
            last_success: AtomicI64::new(0),
            last_draw_millis: AtomicI64::new(0),
            in_hand: Mutex::new(None),
        })
    }

    /// Works until told to stop. A picture in hand is then given back.
    pub async fn run(self: &Arc<Self>, mut stop: watch::Receiver<bool>) -> Result<(), String> {
        let mut clean_at = Instant::now();
        while !*stop.borrow() {
            // Longer than one drawing may take.
            platform_observability::work::beat("pictures", Duration::from_secs(400));
            if Instant::now() >= clean_at {
                clean_at = Instant::now() + CLEAN_EVERY;
                match self
                    .database
                    .clean_planet_pictures(RENDERER_VERSION, self.settings.max_bytes)
                    .await
                {
                    Ok(removed) => tracing::info!(removed, "old pictures removed"),
                    Err(error) => tracing::error!(%error, "old pictures could not be removed"),
                }
            }
            let outcome = tokio::select! {
                outcome = self.draw_next() => outcome,
                _ = stop.changed() => break,
            };
            let wait = match outcome {
                Ok(Outcome::Nothing) => self.settings.idle,
                Ok(_) => continue,
                Err(DrawFault::Database(error)) => {
                    tracing::error!(%error, "picture queue is unavailable");
                    Duration::from_secs(5)
                }
                // Its thread cannot be stopped, only the process can.
                Err(DrawFault::Stuck) => return Err("a drawing did not end".to_string()),
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                _ = stop.changed() => break,
            }
        }
        let in_hand = self.in_hand().take();
        if let Some(picture) = in_hand {
            self.database.release_planet_picture(&picture).await?;
        }
        Ok(())
    }

    fn in_hand(&self) -> std::sync::MutexGuard<'_, Option<ClaimedPicture>> {
        self.in_hand.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes one picture from the queue, draws and stores it.
    pub async fn draw_next(&self) -> Result<Outcome, DrawFault> {
        let claimed = self
            .database
            .claim_planet_picture(RENDERER_VERSION)
            .await
            .map_err(DrawFault::Database)?;
        self.last_success.store(unix_now(), Ordering::Relaxed);
        let Some(picture) = claimed else {
            return Ok(Outcome::Nothing);
        };
        *self.in_hand() = Some(picture.clone());
        let outcome = self.draw(&picture).await;
        *self.in_hand() = None;
        outcome
    }

    async fn draw(&self, picture: &ClaimedPicture) -> Result<Outcome, DrawFault> {
        let started = Instant::now();
        let (key, threads) = (picture.key.clone(), self.settings.threads);
        let mut work = tokio::task::spawn_blocking(move || draw_webp(&key, threads));
        let mut keep = tokio::time::interval(Duration::from_secs_f64(PICTURE_CLAIM_SECONDS / 4.0));
        keep.tick().await;
        let result = loop {
            tokio::select! {
                done = &mut work => break done.unwrap_or_else(|error| Err(error.to_string())),
                _ = keep.tick() => {
                    if started.elapsed() > DRAW_LIMIT {
                        self.give_up(picture, "the drawing did not end in time").await?;
                        return Err(DrawFault::Stuck);
                    }
                    // If this fails the claim still lasts for a while.
                    if let Err(error) = self.database.keep_planet_picture(picture).await {
                        tracing::warn!(%error, "claim could not be renewed");
                    }
                }
            }
        };
        let content = match result {
            Ok(content) => content,
            Err(error) => {
                self.give_up(picture, &error).await?;
                return Ok(Outcome::Failed);
            }
        };
        let millis = started.elapsed().as_millis() as i64;
        let stored = self
            .database
            .finish_planet_picture(picture, &content)
            .await
            .map_err(DrawFault::Database)?;
        if !stored {
            return Ok(Outcome::Lost);
        }
        self.drawn.fetch_add(1, Ordering::Relaxed);
        self.last_draw_millis.store(millis, Ordering::Relaxed);
        tracing::info!(
            image = %picture.key.image,
            archetype = %picture.key.archetype,
            millis,
            bytes = content.len(),
            "picture drawn"
        );
        Ok(Outcome::Drawn)
    }

    async fn give_up(&self, picture: &ClaimedPicture, error: &str) -> Result<(), DrawFault> {
        self.failed.fetch_add(1, Ordering::Relaxed);
        tracing::error!(
            image = %picture.key.image,
            archetype = %picture.key.archetype,
            attempts = picture.attempts,
            %error,
            "picture could not be drawn"
        );
        self.database
            .fail_planet_picture(picture, error)
            .await
            .map(|_| ())
            .map_err(DrawFault::Database)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrawFault {
    Database(String),
    /// A drawing goes on without end.
    Stuck,
}

fn draw_webp(key: &PictureKey, threads: usize) -> Result<Vec<u8>, String> {
    let spec = spec_of(key).ok_or("this renderer does not know the picture")?;
    let image = std::panic::catch_unwind(AssertUnwindSafe(|| {
        spec.draw(RenderExecutionMode::MultiThreaded { threads })
    }))
    .map_err(|_| "the renderer panicked")?;
    to_webp(&image)
}

/// Draws the pictures that stand in for those not drawn yet: one per family
/// and view. They are part of the gateway; see its `planet_base` directory.
pub fn write_base_set(directory: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(directory)?;
    let threads = WorkerSettings::from_env()
        .map_err(|error| anyhow::anyhow!(error))?
        .threads;
    for (family, archetype, seed) in BASE_PLANETS {
        for (kind, phase) in [
            (PictureKind::Globe128, GlobePhase::Day),
            (PictureKind::Globe512, GlobePhase::Day),
            (PictureKind::Globe512, GlobePhase::Night),
            (PictureKind::Orbit1280, GlobePhase::Day),
            (PictureKind::Orbit1280, GlobePhase::Night),
            (PictureKind::Surface1280, GlobePhase::Day),
            (PictureKind::Surface1280, GlobePhase::Night),
        ] {
            let spec = PictureSpec {
                kind,
                archetype: known_archetype(archetype)
                    .ok_or_else(|| anyhow::anyhow!("unknown archetype {archetype}"))?,
                parent: None,
                seed,
                phase,
                development: 0,
            };
            let night = if phase == GlobePhase::Night {
                "-night"
            } else {
                ""
            };
            anyhow::ensure!(spec.family().key() == family, "{archetype} is not {family}");
            let name = format!("{family}-{}{night}.webp", kind.key());
            let pack = if PACKED_OTHERWISE.contains(&name.as_str()) {
                to_webp_with_other_bytes
            } else {
                to_webp
            };
            let image = spec.draw(RenderExecutionMode::MultiThreaded { threads });
            let webp = pack(&image).map_err(|error| anyhow::anyhow!(error))?;
            std::fs::write(directory.join(name), webp)?;
        }
        println!("{family}");
    }
    Ok(())
}

/// Draws the strip of cloud that the player site lets drift over landscapes,
/// `clouds.webp` in its `static/art` directory.
pub fn write_layer_set(directory: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(directory)?;
    let size = RenderSize {
        width: 1024,
        height: 192,
    };
    // Soft shapes keep nothing of a finer quality.
    let webp = encode::to_small_webp(&render_cloud_strip(size, 36))
        .map_err(|error| anyhow::anyhow!(error))?;
    std::fs::write(directory.join("clouds.webp"), webp)?;
    Ok(())
}

/// `scripts/deploy/check-public.sh` reads every file. In these the packed bytes
/// happened to look like something it searches for.
const PACKED_OTHERWISE: [&str; 1] = ["gas-giant-globe-512-night.webp"];

/// A typical planet of each family. Real planets have seeds below 2^52, so
/// none of them looks exactly like one of these.
const BASE_PLANETS: [(&str, &str, u64); 15] = [
    ("rocky", "mercury-like", 1 << 60 | 3),
    ("moon", "captured-moon", 1 << 60 | 3),
    ("temperate", "earth-like", 1 << 60 | 3),
    ("ocean", "ocean", 1 << 60 | 3),
    ("desert", "desert-dune", 1 << 60 | 3),
    ("ice", "cryogenic-ice", 1 << 60 | 3),
    ("gas-giant", "banded-gas-giant", 1 << 60 | 3),
    ("ice-giant", "blue-ice-giant", 1 << 60 | 3),
    ("lava", "lava-magma", 1 << 60 | 3),
    ("sulfur", "sulfur-io-like", 1 << 60 | 3),
    ("clouded", "venus-like", 1 << 60 | 3),
    ("carbon", "carbon", 1 << 60 | 3),
    ("exotic", "hydrocarbon-titan-like", 1 << 60 | 3),
    ("eyeball", "tidally-locked-eyeball", 1 << 60 | 3),
    ("city", "ecumenopolis", 1 << 60 | 3),
];

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}
