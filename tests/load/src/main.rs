//! Fills a universe, lets players race through the real gateway, and checks
//! afterwards from its own books that nothing was doubled and nothing was lost.
//!
//!     cargo run --manifest-path tests/load/Cargo.toml -- --help
//!
//! It makes its own database with the test harness. There is no way to point it
//! at another one.

mod books;
mod game;
mod indexes;
mod measure;
mod plans;
mod player;
mod races;
mod services;
mod watch;
mod world;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const HELP: &str = "\
Load run of Universus. Options, each with a value:
  --bins DIR             the built services (needed)
  --out DIR              where logs and the report go (needed)
  --players N            accounts in the universe (3000)
  --active N             of them, how many play (200)
  --sockets N            of them, how many keep a live connection (50)
  --history N            old flights for each account (10)
  --seconds N            how long they play (60)
  --actions N            stop earlier, after so many requests (no limit)
  --pause-ms N           mean pause of a player between two actions (2000)
  --gateways N           gateway processes (1)
  --schedulers N         scheduler processes, which land the fleets (1)
  --kill-every N        seconds between two killed services (never: 0)
  --stop-schedulers N    after a quarter of the time they stand still for N seconds;
                         `course` in the report shows how fast they catch up (0)
  --deletion on|off      the daily deletion runs meanwhile (off)
  --ledger on|off        keep the books; off measures without their cost (on)
  --prove on|off         afterwards plants known faults: the check must find them (off)
  --plans on|off        nobody plays; only the daily deletion is measured,
                         without and with the indexes of step 289 (off)
  --max-connections N   of the database (100, as in the Compose file)
  --shared-buffers SIZE  of the database (128MB, as in the Compose file)
Exit code 1 means that the books found a fault.";

pub struct Options {
    pub bins: PathBuf,
    pub out: PathBuf,
    pub players: usize,
    pub active: usize,
    pub sockets: usize,
    pub history: usize,
    pub seconds: u64,
    pub actions: u64,
    pub pause: Duration,
    pub gateways: usize,
    pub schedulers: usize,
    pub kill_every: u64,
    pub stop_schedulers: u64,
    pub deletion: bool,
    pub ledger: bool,
    pub plans: bool,
    pub prove: bool,
    pub max_connections: u32,
    pub shared_buffers: String,
}

impl Options {
    fn read(arguments: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut options = Self {
            bins: PathBuf::new(),
            out: PathBuf::new(),
            players: 3000,
            active: 200,
            sockets: 50,
            history: 10,
            seconds: 60,
            actions: u64::MAX,
            pause: Duration::from_millis(2000),
            gateways: 1,
            schedulers: 1,
            kill_every: 0,
            stop_schedulers: 0,
            deletion: false,
            ledger: true,
            plans: false,
            prove: false,
            max_connections: 100,
            shared_buffers: "128MB".into(),
        };
        let mut arguments = arguments.into_iter();
        while let Some(name) = arguments.next() {
            let value = arguments.next().ok_or(HELP)?;
            let number = || {
                value
                    .parse::<u64>()
                    .map_err(|_| format!("{name}: {value}?"))
            };
            let switch = || match value.as_str() {
                "on" => Ok(true),
                "off" => Ok(false),
                _ => Err(format!("{name}: on or off")),
            };
            match name.as_str() {
                "--bins" => options.bins = value.into(),
                "--out" => options.out = value.into(),
                "--players" => options.players = number()? as usize,
                "--active" => options.active = number()? as usize,
                "--sockets" => options.sockets = number()? as usize,
                "--history" => options.history = number()? as usize,
                "--seconds" => options.seconds = number()?,
                "--actions" => options.actions = number()?,
                "--pause-ms" => options.pause = Duration::from_millis(number()?),
                "--gateways" => options.gateways = number()?.max(1) as usize,
                "--schedulers" => options.schedulers = number()?.max(1) as usize,
                "--kill-every" => options.kill_every = number()?,
                "--stop-schedulers" => options.stop_schedulers = number()?,
                "--deletion" => options.deletion = switch()?,
                "--plans" => options.plans = switch()?,
                "--prove" => options.prove = switch()?,
                "--ledger" => options.ledger = switch()?,
                "--max-connections" => options.max_connections = number()? as u32,
                // Goes into a statement.
                "--shared-buffers" if value.chars().all(|c| c.is_ascii_alphanumeric()) => {
                    options.shared_buffers = value;
                }
                _ => return Err(HELP.into()),
            }
        }
        if options.bins.as_os_str().is_empty() || options.out.as_os_str().is_empty() {
            return Err(HELP.into());
        }
        // Four homes in a galaxy of 499 systems, nine galaxies.
        if !(100..=13_000).contains(&options.players) {
            return Err("--players: 100 to 13000".into());
        }
        options.active = options.active.clamp(10, options.players);
        options.sockets = options.sockets.min(options.active);
        Ok(options)
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let options = match Options::read(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    match run(options).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(message) => {
            eprintln!("the run failed: {message}");
            ExitCode::from(2)
        }
    }
}

async fn run(options: Options) -> Result<bool, String> {
    std::fs::create_dir_all(&options.out).map_err(|error| error.to_string())?;
    let mut world = world::create(&options).await?;
    if options.plans {
        let plans = plans::deletion(&mut world.owner).await;
        let text = serde_json::to_string_pretty(&plans).map_err(|error| error.to_string())?;
        std::fs::write(options.out.join("plans.json"), text).map_err(|error| error.to_string())?;
        return Ok(true);
    }
    let bank = adapter_provider_payments::fake::FakeStripe::run().await;
    let mut services = services::Services::start(
        &world.db,
        options.bins.clone(),
        options.out.join("logs"),
        options.gateways,
        options.schedulers,
        bank.settings(),
    )
    .await?;
    let numbers: Vec<(String, u32)> = services
        .all()
        .map(|service| (format!("{} {}", service.name, service.port), service.id()))
        .collect();
    println!("services: {numbers:?}");
    let processes = Arc::new(Mutex::new(numbers));
    let ports = services.ports(&world.db.connection_url(), bank.base_url());
    let game = Arc::new(game::Game::new(
        world.people.clone(),
        options.active,
        services
            .gateways
            .iter()
            .map(|gateway| format!("http://127.0.0.1:{}", gateway.port))
            .collect(),
        format!("ws://127.0.0.1:{}/ws", services.realtime.port),
        bank,
    ));

    // Every statement of a service costs this at least.
    let mut round_trips = Vec::new();
    for _ in 0..200 {
        let sent = Instant::now();
        world
            .owner
            .query_one("SELECT 1", &[])
            .await
            .map_err(|error| error.to_string())?;
        round_trips.push(sent.elapsed().as_micros() as u32);
    }
    round_trips.sort_unstable();
    let round_trip = measure::share(&round_trips, 0.5);
    println!("a statement goes to the database and back in {round_trip} ms");

    let seen = Arc::new(Mutex::new(watch::Seen::default()));
    let watcher = tokio::spawn(watch::watch(
        game.clone(),
        world.db.client().await,
        world.db.server().container_name().to_string(),
        ports,
        processes.clone(),
        seen.clone(),
    ));
    let started = Instant::now();
    let mut players = tokio::task::JoinSet::new();
    for who in 0..options.active {
        players.spawn(player::play(game.clone(), who, options.pause));
    }
    for who in 0..options.sockets {
        players.spawn(player::watch(game.clone(), who));
    }
    let deletion = async {
        if !options.deletion {
            return Value::Null;
        }
        tokio::time::sleep(Duration::from_secs(options.seconds / 4)).await;
        match world::daily_deletion(world.db.connection_url(), &world.owner).await {
            Ok((removed, took)) => {
                json!({ "removed": removed, "seconds": took.as_secs_f64() })
            }
            Err(error) => json!({ "error": error }),
        }
    };
    let mut kills = Vec::new();
    let play = async {
        let mut next_kill = options.kill_every;
        let mut stop_schedulers = options.stop_schedulers > 0;
        let mut last_word = Instant::now();
        while started.elapsed().as_secs() < options.seconds
            && game.measured.total() < options.actions
            && !game.is_over()
        {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if options.kill_every > 0 && started.elapsed().as_secs() >= next_kill {
                next_kill += options.kill_every;
                let binaries = services.binaries.clone();
                let logs = services.logs.clone();
                let count = services.all().count();
                let turn = kills.len() % count;
                if let Some(service) = services.all().nth(turn) {
                    service.kill();
                    kills.push(service.name);
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    service.restart(&binaries, &logs)?;
                    let name = format!("{} {}", service.name, service.port);
                    let mut list = processes.lock().unwrap();
                    list.retain(|(known, _)| *known != name);
                    list.push((name, service.id()));
                }
                services.wait_until_ready().await?;
            }
            if stop_schedulers && started.elapsed().as_secs() >= options.seconds / 4 {
                stop_schedulers = false;
                let is_scheduler =
                    |service: &&mut services::Service| service.name == "app-scheduler-worker";
                services
                    .all()
                    .filter(is_scheduler)
                    .for_each(|one| one.kill());
                println!("schedulers stopped at {} s", started.elapsed().as_secs());
                tokio::time::sleep(Duration::from_secs(options.stop_schedulers)).await;
                let binaries = services.binaries.clone();
                let logs = services.logs.clone();
                for service in services.all().filter(is_scheduler) {
                    service.restart(&binaries, &logs)?;
                }
                println!("schedulers back at {} s", started.elapsed().as_secs());
                services.wait_until_ready().await?;
            }
            for service in services.all() {
                if service.has_ended() {
                    let lines = service.last_lines(20);
                    return Err(format!("{} ended by itself:\n{lines}", service.name));
                }
            }
            if last_word.elapsed() > Duration::from_secs(30) {
                last_word = Instant::now();
                println!(
                    "{:>5} s  {:>9} requests  {} failed",
                    started.elapsed().as_secs(),
                    game.measured.total(),
                    game.measured.failures()
                );
            }
        }
        Ok(())
    };
    let (played, deletion) = tokio::join!(play, deletion);
    let took = started.elapsed();
    game.stop.store(true, Ordering::Relaxed);
    let end = tokio::time::sleep(Duration::from_secs(45));
    tokio::pin!(end);
    loop {
        tokio::select! {
            finished = players.join_next() => match finished {
                Some(Err(error)) => eprintln!("a player broke off: {error}"),
                Some(Ok(())) => {}
                None => break,
            },
            () = &mut end => {
                println!("{} players still wait for an answer", players.len());
                players.abort_all();
                break;
            }
        }
    }
    let _ = watcher.await;
    played?;
    let requests = game.measured.total();
    println!("{requests} requests in {:.0} s", took.as_secs_f64());

    // What is under way comes home before the books are closed.
    let settled = settle(&world.owner)
        .await
        .map_err(|error| error.to_string())?;
    println!("under way at the end: {settled}");
    let complaints: Vec<Value> = services
        .all()
        .flat_map(|service| {
            let name = service.name;
            service
                .complaints()
                .into_iter()
                .take(25)
                .map(move |(line, count)| json!({ "service": name, "line": line, "count": count }))
                .collect::<Vec<_>>()
        })
        .collect();
    drop(services);
    let delays = watch::delays(&world.owner)
        .await
        .map_err(|error| error.to_string())?;
    let database_log = world::database_log(world.db.server().container_name());
    let indexes = indexes::report(&world.owner).await;
    println!("statements read; now the books");
    let (faults, books) = if options.ledger {
        // Books that cannot be read are no proof, and the numbers are kept.
        books::check(&world.owner, &game, world::UNIVERSE_SPEED)
            .await
            .unwrap_or_else(|error| {
                let unread = [("the books cannot be read".to_string(), vec![error.into()])];
                (unread.into(), Value::Null)
            })
    } else {
        Default::default()
    };
    let version: String = world
        .owner
        .query_one("SELECT version()", &[])
        .await
        .map_err(|error| error.to_string())?
        .get(0);
    let report = json!({
        "conditions": {
            "database": version,
            "maxConnections": options.max_connections,
            "sharedBuffers": options.shared_buffers,
            "databaseFiles": "in memory, fsync off: a disk makes writes slower than here",
            "universeSpeed": world::UNIVERSE_SPEED,
            "fleetSpeedMilli": world::FLEET_SPEED_MILLI,
            "system": std::env::consts::OS,
            "processors": std::thread::available_parallelism().map_or(0, usize::from),
            "players": options.players, "active": options.active, "sockets": options.sockets,
            "pauseMilliseconds": options.pause.as_millis() as u64,
            "gateways": options.gateways, "schedulers": options.schedulers, "ledger": options.ledger,
            "requestLimits": "raised to their maximum",
            "newPlayerProtection": "off",
            "databaseRoundTripMilliseconds": round_trip,
        },
        "seconds": took.as_secs_f64(),
        "requests": requests,
        "requestsPerSecond": requests as f64 / took.as_secs_f64(),
        "answers": game.measured.report(),
        "events": game.events_received.load(Ordering::Relaxed),
        "socketsLost": game.sockets_lost.load(Ordering::Relaxed),
        "delays": delays,
        "state": seen.lock().unwrap().report(),
        "space": seen.lock().unwrap().space_report(requests),
        "stillUnderWay": settled,
        "dailyDeletion": deletion,
        "killed": kills,
        "complaints": complaints,
        "databaseLog": database_log,
        "books": books,
        "faults": faults.iter().map(|(name, found)| (name.clone(), json!({
            "count": found.len(), "examples": found.iter().take(64).collect::<Vec<_>>(),
        }))).collect::<serde_json::Map<_, _>>(),
        "indexes": indexes,
    });
    let path = options.out.join("report.json");
    let text = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
    std::fs::write(&path, text).map_err(|error| error.to_string())?;
    println!("report: {}", path.display());
    for (name, found) in &faults {
        println!("FAULT {name}: {}", found.len());
    }
    if !options.ledger {
        println!("without books, so this run proves nothing about lost or doubled goods");
    } else if faults.is_empty() {
        println!("the books explain everything");
        if options.prove {
            books::prove(&world.owner, &game, world::UNIVERSE_SPEED).await?;
        }
    }
    Ok(faults.is_empty())
}

/// Waits while fleets still land, for two minutes at most.
async fn settle(owner: &tokio_postgres::Client) -> Result<Value, tokio_postgres::Error> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let started = Instant::now();
    loop {
        let row = owner
            .query_one(
                "SELECT count(*) FILTER (WHERE phase_due_at <= now()), count(*) FROM fleets
                 WHERE status IN ('outbound', 'holding', 'returning')",
                &[],
            )
            .await?;
        let (due, flying): (i64, i64) = (row.get(0), row.get(1));
        if due == 0 || Instant::now() > deadline {
            let seconds = started.elapsed().as_secs_f64();
            return Ok(json!({ "due": due, "flying": flying, "seconds": seconds }));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
