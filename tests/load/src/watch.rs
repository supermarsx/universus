//! Looks at the database and the processes while the players play.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio_postgres::Client;

use crate::game::Game;

#[derive(Default)]
pub struct Seen {
    samples: Vec<Value>,
    /// Blocked statement and the one it waited for, with the longest wait.
    blocked: BTreeMap<(String, String), (u64, f64)>,
    memory: BTreeMap<String, u64>,
    sockets: BTreeMap<String, u64>,
    /// At the start and now.
    space: Option<(Space, Space)>,
    /// Why the run ended before its time.
    pub stopped: Option<String>,
}

/// In kibibytes.
#[derive(Debug, Clone, Copy)]
pub struct Space {
    /// What is left for everybody on the disk that Docker uses.
    pub docker_free: u64,
    /// The files of the database of this run.
    pub used: u64,
    pub free: u64,
}

const GIB: u64 = 1024 * 1024;
/// Others work on the same disk. A run does not begin with less than the first,
/// and ends itself with less than the second.
pub const FREE_TO_START: u64 = 60 * GIB;
const FREE_TO_GO_ON: u64 = 40 * GIB;

/// `None` if it cannot be told, which counts as too little.
pub fn space(container: &str) -> Option<Space> {
    let output = Command::new("docker")
        .args(["exec", container, "df", "-Pk", "/"])
        .arg("/var/lib/postgresql/data")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut lines = text.lines().skip(1).map(|line| {
        let numbers: Vec<u64> = line
            .split_whitespace()
            .filter_map(|word| word.parse().ok())
            .collect();
        numbers
    });
    let (docker, own) = (lines.next()?, lines.next()?);
    Some(Space {
        docker_free: *docker.get(2)?,
        used: *own.get(1)?,
        free: *own.get(2)?,
    })
}

fn too_little(space: Option<Space>) -> Option<String> {
    match space {
        None => Some("the free space cannot be read".into()),
        Some(space) if space.docker_free < FREE_TO_GO_ON => Some(format!(
            "only {} GiB are free on Docker's disk",
            space.docker_free / GIB
        )),
        // A checkpoint and the check of the books need some, too.
        Some(space) if space.free < (space.used + space.free) / 5 => {
            Some("the files of the database fill four fifths of their space".into())
        }
        Some(_) => None,
    }
}

const STATE: &str = "
    SELECT jsonb_build_object(
        'connections', (SELECT count(*) FROM pg_stat_activity WHERE backend_type = 'client backend'),
        'active', (SELECT count(*) FROM pg_stat_activity
                   WHERE backend_type = 'client backend' AND state = 'active'),
        'inTransaction', (SELECT count(*) FROM pg_stat_activity
                          WHERE state LIKE 'idle in transaction%'),
        'waitingForLock', (SELECT count(*) FROM pg_stat_activity WHERE wait_event_type = 'Lock'),
        'longestTransaction', (SELECT COALESCE(max(EXTRACT(EPOCH FROM clock_timestamp()
                               - xact_start)), 0)::FLOAT8 FROM pg_stat_activity
                               WHERE backend_type = 'client backend' AND state <> 'idle'),
        'fleetsDue', (SELECT count(*) FROM fleets WHERE phase_due_at <= now()
                      AND status IN ('outbound', 'holding', 'returning')),
        'oldestFleet', (SELECT COALESCE(max(EXTRACT(EPOCH FROM now() - phase_due_at)), 0)::FLOAT8
                        FROM fleets WHERE phase_due_at <= now()
                        AND status IN ('outbound', 'holding', 'returning')),
        'fleetsInFlight', (SELECT count(*) FROM fleets
                           WHERE status IN ('outbound', 'holding', 'returning')),
        'ordersDue', (SELECT count(*) FROM construction_queue WHERE status = 'queued'
                      AND end_time <= now() AT TIME ZONE 'UTC')
                   + (SELECT count(*) FROM research_queue WHERE status = 'queued'
                      AND end_time <= now() AT TIME ZONE 'UTC'),
        'oldestOrder', (SELECT COALESCE(max(EXTRACT(EPOCH FROM now() AT TIME ZONE 'UTC'
                        - end_time)), 0)::FLOAT8 FROM (
                        SELECT end_time FROM construction_queue WHERE status = 'queued'
                        UNION ALL SELECT end_time FROM research_queue WHERE status = 'queued')
                        AS orders))";

const BLOCKED: &str = "
    SELECT left(regexp_replace(waiting.query, '\\s+', ' ', 'g'), 160),
           left(regexp_replace(holding.query, '\\s+', ' ', 'g'), 160),
           EXTRACT(EPOCH FROM clock_timestamp() - waiting.query_start)::FLOAT8
    FROM pg_stat_activity AS waiting
    CROSS JOIN LATERAL unnest(pg_blocking_pids(waiting.pid)) AS blocker (pid)
    JOIN pg_stat_activity AS holding ON holding.pid = blocker.pid
    WHERE waiting.wait_event_type = 'Lock'";

/// The memory of one process in kibibytes.
fn memory_of(process: u32) -> Option<u64> {
    if cfg!(windows) {
        let output = Command::new("tasklist")
            .args(["/FO", "CSV", "/NH", "/FI", &format!("PID eq {process}")])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let last = text.trim().rsplit("\",\"").next()?;
        let digits: String = last.chars().filter(char::is_ascii_digit).collect();
        digits.parse().ok()
    } else {
        let status = std::fs::read_to_string(format!("/proc/{process}/status")).ok()?;
        let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
        line.split_whitespace().nth(1)?.parse().ok()
    }
}

/// Connections by the service they go to and by state. Many that were closed a
/// moment ago mean that somebody opens a new one for every request.
fn connections(ports: &[(String, u16)]) -> BTreeMap<String, u64> {
    let (program, arguments) = if cfg!(windows) {
        ("netstat", ["-an", "-p", "TCP"].as_slice())
    } else {
        ("ss", ["-tan"].as_slice())
    };
    let mut found = BTreeMap::new();
    let Ok(output) = Command::new(program).args(arguments).output() else {
        return found;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let state = if line.contains("TIME_WAIT") || line.contains("TIME-WAIT") {
            "closed"
        } else if line.contains("ESTAB") {
            "open"
        } else {
            continue;
        };
        *found.entry(format!("all {state}")).or_default() += 1;
        for (name, port) in ports {
            let end = format!(":{port}");
            if line.split_whitespace().any(|word| word.ends_with(&end)) {
                *found.entry(format!("{name} {state}")).or_default() += 1;
            }
        }
    }
    found
}

/// Samples once a second until the run is over.
pub async fn watch(
    game: Arc<Game>,
    client: Client,
    container: String,
    ports: Vec<(String, u16)>,
    processes: Arc<Mutex<Vec<(String, u32)>>>,
    seen: Arc<Mutex<Seen>>,
) {
    let started = Instant::now();
    let mut round = 0_u64;
    while !game.is_over() {
        let requests = game.measured.total();
        match client.query_one(&format!("SELECT ({STATE})"), &[]).await {
            Ok(row) => {
                let mut state: Value = row.get(0);
                state["second"] = started.elapsed().as_secs().into();
                state["requests"] = requests.into();
                seen.lock().unwrap().samples.push(state);
            }
            Err(error) => eprintln!("the state cannot be read: {error}"),
        }
        if let Ok(rows) = client.query(BLOCKED, &[]).await {
            let mut seen = seen.lock().unwrap();
            for row in rows {
                let entry = seen.blocked.entry((row.get(0), row.get(1))).or_default();
                entry.0 += 1;
                entry.1 = entry.1.max(row.get(2));
            }
        }
        if round.is_multiple_of(10) {
            let list = processes.lock().unwrap().clone();
            let container = container.clone();
            let ports = ports.clone();
            let (found, sockets, space) = tokio::task::spawn_blocking(move || {
                let mut found: Vec<(String, u64)> = list
                    .into_iter()
                    .filter_map(|(name, process)| Some((name, memory_of(process)?)))
                    .collect();
                let output = Command::new("docker")
                    .args([
                        "stats",
                        "--no-stream",
                        "--format",
                        "{{.MemUsage}}",
                        &container,
                    ])
                    .output();
                if let Ok(output) = output {
                    let text = String::from_utf8_lossy(&output.stdout).into_owned();
                    let used = text
                        .split('/')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let split = used.find(|c: char| c.is_ascii_alphabetic());
                    if let Some((amount, unit)) = split.map(|place| used.split_at(place)) {
                        let factor = match unit {
                            "GiB" => 1024.0 * 1024.0,
                            "MiB" => 1024.0,
                            _ => 1.0,
                        };
                        let amount = amount.parse::<f64>().unwrap_or_default() * factor;
                        // The files are in memory here, so they count too.
                        found.push(("database with its files".into(), amount as u64));
                    }
                }
                (found, connections(&ports), space(&container))
            })
            .await
            .unwrap_or_default();
            let mut seen = seen.lock().unwrap();
            if let Some(now) = space {
                let first = seen.space.map_or(now, |(first, _)| first);
                seen.space = Some((first, now));
            }
            if let Some(reason) = too_little(space) {
                println!("the run stops itself: {reason}");
                seen.stopped = Some(reason);
                game.stop.store(true, Ordering::Relaxed);
            }
            for (name, count) in sockets {
                let most = seen.sockets.entry(name).or_default();
                *most = count.max(*most);
            }
            for (name, amount) in found {
                let most = seen.memory.entry(name).or_default();
                *most = amount.max(*most);
            }
        }
        round += 1;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

impl Seen {
    fn most(&self, name: &str) -> f64 {
        let values = self.samples.iter().filter_map(|state| state[name].as_f64());
        values.fold(0.0, f64::max)
    }

    /// `requests` were made between the first and the last look.
    pub fn space_report(&self, requests: u64) -> Value {
        let Some((first, last)) = self.space else {
            return Value::Null;
        };
        let grown = last.used.saturating_sub(first.used);
        json!({
            "databaseKiBAtStart": first.used,
            "databaseKiBAtEnd": last.used,
            "KiBForEachRequest": grown as f64 / requests.max(1) as f64,
            "dockerFreeGiB": last.docker_free / GIB,
            "stopped": self.stopped,
        })
    }

    pub fn report(&self) -> Value {
        let mut blocked: Vec<_> = self.blocked.iter().collect();
        blocked.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
        // About twenty lines, so that growth over time can be seen.
        let step = (self.samples.len() / 20).max(1);
        json!({
            "most": {
                "connections": self.most("connections"),
                "active": self.most("active"),
                "waitingForLock": self.most("waitingForLock"),
                "longestTransaction": self.most("longestTransaction"),
                "fleetsDue": self.most("fleetsDue"),
                "oldestFleet": self.most("oldestFleet"),
                "ordersDue": self.most("ordersDue"),
                "oldestOrder": self.most("oldestOrder"),
            },
            "memoryKiB": self.memory,
            "networkConnections": self.sockets,
            "blocked": blocked.iter().take(15).map(|((waiting, holding), (count, longest))| json!({
                "waiting": waiting, "for": holding, "seen": count, "longestSeconds": longest,
            })).collect::<Vec<_>>(),
            "course": self.samples.iter().step_by(step).collect::<Vec<_>>(),
        })
    }
}

/// How late fleets were, from the times that the game wrote down itself.
pub async fn delays(owner: &Client) -> Result<Value, tokio_postgres::Error> {
    let row = owner
        .query_one(
            "SELECT jsonb_build_object('arrivals', arrivals.found, 'returns', returns.found,
                        'deadlocks', (SELECT deadlocks FROM pg_stat_database
                                      WHERE datname = current_database()),
                        'rollbacks', (SELECT xact_rollback FROM pg_stat_database
                                      WHERE datname = current_database()),
                        'fleetsWithFailures', (SELECT count(*) FROM fleets
                                               WHERE failed_attempts > 0))
             FROM (
                 SELECT to_jsonb(delay) AS found FROM (
                     SELECT count(*), max(late) AS most,
                            percentile_cont(ARRAY[0.5, 0.95, 0.99]) WITHIN GROUP (ORDER BY late)
                                AS p50_p95_p99
                     FROM (SELECT EXTRACT(EPOCH FROM arrival_resolved_at - arrives_at)::FLOAT8 AS late
                           FROM fleets WHERE arrival_resolved_at IS NOT NULL
                             AND recalled_at IS NULL AND command_id NOT LIKE 'old-%') AS fleets
                 ) AS delay) AS arrivals
             CROSS JOIN (
                 SELECT to_jsonb(delay) AS found FROM (
                     SELECT count(*), max(late) AS most,
                            percentile_cont(ARRAY[0.5, 0.95, 0.99]) WITHIN GROUP (ORDER BY late)
                                AS p50_p95_p99
                     FROM (SELECT EXTRACT(EPOCH FROM return_resolved_at - returns_at)::FLOAT8 AS late
                           FROM fleets WHERE return_resolved_at IS NOT NULL
                             AND command_id NOT LIKE 'old-%') AS fleets
                 ) AS delay) AS returns",
            &[],
        )
        .await?;
    Ok(row.get(0))
}
