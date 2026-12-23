//! The database of a run: one of the test harness, filled, with the books open.

use std::process::Command;
use std::time::{Duration, Instant};

use platform_testkit::{TestDatabase, TestServer};
use tokio_postgres::Client;

use crate::game::{Person, Site, PASSWORD};
use crate::Options;

/// What is faster than in an ordinary universe, so that an hour shows what
/// otherwise takes days. The report states it.
pub const UNIVERSE_SPEED: i32 = 5;
pub const FLEET_SPEED_MILLI: i32 = 100_000;

pub struct World {
    pub db: TestDatabase,
    pub owner: Client,
    pub people: Vec<Person>,
}

fn in_container(container: &str, script: &str) -> Result<String, String> {
    let output = Command::new("docker")
        .args(["exec", container, "su", "postgres", "-c", script])
        .output()
        .map_err(|error| format!("docker exec: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

/// What the database complained about, most frequent first. The statement after
/// a deadlock names both sides.
pub fn database_log(container: &str) -> Vec<String> {
    let script = "grep -E 'ERROR|FATAL|PANIC|deadlock' /tmp/load.log | \
                  sed -E 's/^.*(ERROR|FATAL|PANIC|DETAIL)/\\1/; s/[0-9]+/#/g' | \
                  sort | uniq -c | sort -rn | head -40; \
                  grep -A 150 'deadlock detected' /tmp/load.log | head -1500";
    in_container(container, script)
        .unwrap_or_else(|error| error)
        .lines()
        .map(str::to_string)
        .collect()
}

/// Only the harness gives out databases, and it starts its own server for this
/// run. There is no option to name another one.
pub async fn create(options: &Options) -> Result<World, String> {
    let text = |error: tokio_postgres::Error| {
        error.as_db_error().map_or_else(
            || error.to_string(),
            |error| {
                format!(
                    "{} {:?} {:?}",
                    error.message(),
                    error.where_(),
                    error.detail()
                )
            },
        )
    };
    let server = TestServer::start().await;
    let container = server.container_name().to_string();
    println!("database container: {container}");
    let free = crate::watch::space(&container).map_or(0, |space| space.docker_free);
    if free < crate::watch::FREE_TO_START {
        return Err(format!(
            "only {} GiB are free on Docker's disk",
            free / 1024 / 1024
        ));
    }
    let mark: String;
    {
        // Counting statements needs a library that is loaded at the start.
        let db = server.create_empty_database().await;
        let client = db.client().await;
        for setting in [
            "shared_preload_libraries = 'pg_stat_statements'".to_string(),
            "track_io_timing = on".to_string(),
            format!("max_connections = {}", options.max_connections),
            format!("shared_buffers = '{}'", options.shared_buffers),
            // The files are in memory, and the journal is not worth keeping.
            "max_wal_size = '256MB'".to_string(),
        ] {
            client
                .batch_execute(&format!("ALTER SYSTEM SET {setting}"))
                .await
                .map_err(text)?;
        }
        // The harness marks its server on the command line, which a restart with
        // options of its own replaces. The same mark, from the same server.
        mark = client
            .query_one(
                "SELECT format('-c universus.disposable=%s -c universus.testkit_token=%s',
                               current_setting('universus.disposable'),
                               current_setting('universus.testkit_token'))",
                &[],
            )
            .await
            .map_err(text)?
            .get(0);
    }
    let restart = format!(
        "pg_ctl restart -w -m fast -l /tmp/load.log -D /var/lib/postgresql/data \
         -o \"{mark} -c fsync=off -c synchronous_commit=off -c full_page_writes=off \
              -c max_connections={} -c pg_stat_statements.track=all\"",
        options.max_connections
    );
    in_container(&container, &restart)?;

    let db = server.create_database().await;
    let owner = db.client().await;
    let marked: String = owner
        .query_one("SELECT current_setting('universus.disposable', true)", &[])
        .await
        .map_err(text)?
        .get(0);
    if marked != "on" {
        return Err("this server was not started by the test harness".into());
    }
    let started = Instant::now();
    owner
        .batch_execute("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .await
        .map_err(text)?;
    owner
        .batch_execute(&format!(
            "UPDATE universes SET speed = {UNIVERSE_SPEED},
                    fleet_speed_multiplier_milli = {FLEET_SPEED_MILLI} WHERE id = 1;
             UPDATE config_parameters SET current_value = max_value::BIGINT::TEXT
             WHERE parameter_key IN ('fleet.launches_per_hour', 'chat.attempts_per_minute',
                 'limits.requests_per_minute', 'limits.changes_per_minute',
                 'limits.public_requests_per_minute', 'limits.sign_in_requests_per_minute');
             UPDATE config_parameters SET current_value = 'false'
             WHERE parameter_key = 'combat.noob_protection_enabled';
             UPDATE payment_settings SET financial_retention_months = 6,
                    allowed_countries = '{{PT}}', minimum_age = 16, terms_version = 'load-v1';
             UPDATE payment_limits SET daily_minor = 100000000, monthly_minor = 1000000000,
                    review_above_minor = 100000000;"
        ))
        .await
        .map_err(text)?;
    let password = platform_auth::hash_password(PASSWORD).map_err(|error| error.to_string())?;
    let fill = include_str!("fill.sql")
        .replace(":password_hash", &password)
        .replace(":players", &options.players.to_string())
        .replace(":history", &options.history.to_string());
    owner.batch_execute(&fill).await.map_err(text)?;
    count_points(&db, &owner).await?;
    println!("filled in {:.1} s", started.elapsed().as_secs_f64());
    if options.ledger {
        owner
            .batch_execute(include_str!("ledger.sql"))
            .await
            .map_err(text)?;
    }
    owner
        .batch_execute("SELECT pg_stat_statements_reset(); SELECT pg_stat_reset(); CHECKPOINT;")
        .await
        .map_err(text)?;
    let people = people(&owner, options.players).await.map_err(text)?;
    Ok(World { db, owner, people })
}

/// The game counts its own points for what the fill made. Without this the
/// nightly check would find every player wrong.
async fn count_points(db: &TestDatabase, owner: &Client) -> Result<(), String> {
    let recount = db.database().recount_scores(None).await?;
    let mut people = Vec::new();
    let mut kinds = Vec::new();
    let mut worths = Vec::new();
    for found in recount.differences {
        people.push(found.user_id);
        kinds.push(found.category);
        worths.push(found.recounted);
    }
    // A point is a thousand resources; what is over is kept beside it.
    owner
        .execute(
            "UPDATE player_scores AS score
             SET economy_score = found.economy / 1000,
                 economy_remainder = (found.economy % 1000)::INTEGER,
                 research_score = found.research / 1000,
                 research_remainder = (found.research % 1000)::INTEGER,
                 military_score = found.military / 1000,
                 military_remainder = (found.military % 1000)::INTEGER,
                 total_score = found.economy / 1000 + found.research / 1000
                               + found.military / 1000
             FROM (SELECT person,
                          COALESCE(max(worth) FILTER (WHERE kind = 'economy'), 0) AS economy,
                          COALESCE(max(worth) FILTER (WHERE kind = 'research'), 0) AS research,
                          COALESCE(max(worth) FILTER (WHERE kind = 'military'), 0) AS military
                   FROM unnest($1::INTEGER[], $2::TEXT[], $3::BIGINT[]) AS one (person, kind, worth)
                   GROUP BY person) AS found
             WHERE score.user_id = found.person",
            &[&people, &kinds, &worths],
        )
        .await
        .map_err(|error| format!("points: {error:?}"))?;
    let left = db.database().recount_scores(None).await?.differences.len();
    if left > 0 {
        return Err(format!(
            "{left} scores of the filled universe are still wrong"
        ));
    }
    Ok(())
}

async fn people(owner: &Client, players: usize) -> Result<Vec<Person>, tokio_postgres::Error> {
    let mut people: Vec<Person> = owner
        .query(
            "SELECT users.id, username, alliance_id,
                    EXISTS (SELECT 1 FROM alliances WHERE founder_id = users.id)
             FROM users WHERE username LIKE 'Load%' ORDER BY substr(username, 5)::INTEGER",
            &[],
        )
        .await?
        .iter()
        .map(|row| Person {
            id: row.get(0),
            name: row.get(1),
            alliance: row.get(2),
            is_founder: row.get(3),
            sites: Vec::new(),
        })
        .collect();
    assert_eq!(people.len(), players, "every player was made");
    let places: std::collections::HashMap<i32, usize> = people
        .iter()
        .enumerate()
        .map(|(place, person)| (person.id, place))
        .collect();
    for row in owner
        .query(
            "SELECT planets.user_id, planets.id, galaxy, system, position, moons.id
             FROM planets LEFT JOIN moons ON moons.planet_id = planets.id
             ORDER BY planets.id",
            &[],
        )
        .await?
    {
        if let Some(&place) = places.get(&row.get::<_, i32>(0)) {
            people[place].sites.push(Site {
                id: row.get(1),
                place: (row.get(2), row.get(3), row.get(4)),
                moon: row.get(5),
            });
        }
    }
    Ok(people)
}

/// Deletes old records as the privacy worker does once a day, with the
/// permissions of a service.
pub async fn daily_deletion(url: String, owner: &Client) -> Result<(u64, Duration), String> {
    owner
        .batch_execute("INSERT INTO retention_approvals (reason, counted) VALUES ('load', '{}')")
        .await
        .map_err(|error| error.to_string())?;
    let database =
        platform_db::Database::from_database_url(&url).map_err(|error| error.to_string())?;
    let started = Instant::now();
    let mut total = 0;
    loop {
        match database
            .run_retention_slice("load", Duration::from_secs(5))
            .await
            .map_err(|error| format!("{error:?}"))?
        {
            platform_db::RetentionProgress::Working { removed } => total += removed,
            platform_db::RetentionProgress::Done => return Ok((total, started.elapsed())),
            other => return Err(format!("the daily deletion stopped: {other:?}")),
        }
    }
}
