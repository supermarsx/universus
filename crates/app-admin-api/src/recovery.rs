//! `app-admin-api recovery ...`: the steps between a restored database and
//! opening the game again. scripts/backup/recover.sh calls them in order.

use adapter_provider_payments::{environment_setting, Gateways};
use anyhow::{bail, Context, Result};
use platform_db::{CommunicationEvidenceKey, Database, Restore};
use serde_json::{json, Value};
use std::time::SystemTime;

pub const USAGE: &str = "\
usage: app-admin-api recovery <command>

  settle    bring restored databases into line with what happened after the
            chosen moment: payments, refunds, mail, sign-ins, erased accounts
  check     compare the directory of names with the shards; repairs what it can
  release   let the services in again; refused before settle and check are done

Every command can be repeated. It prints a report and fails if something is left
that must not wait. The addresses are those of the owner of the tables:

  SHARD_OWNER_DATABASES   shard-1=postgres://...;shard-2=postgres://...
  DIRECTORY_OWNER_DATABASE_URL   empty if the first shard holds the directory
  LOST_HOST_FORMAT, LOST_DATABASE_FORMAT   where the same databases are as they
                          were in the end, as a pattern like old-{}; without
                          them everything unclear is settled carefully
  COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 and the settings of the payment gateways";

struct ShardToSettle {
    name: String,
    database: Database,
    /// As it was in the end.
    lost: Option<Database>,
}

type Shards = Vec<ShardToSettle>;

fn setting(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn connect(name: &str, url: &str) -> Result<Database> {
    Database::from_database_url(url)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("the address of {name}"))
}

fn databases() -> Result<Shards> {
    let variable = "SHARD_OWNER_DATABASES";
    let lost = |name: &str| setting(name).filter(|format| format.contains("{}"));
    let (host, database) = (lost("LOST_HOST_FORMAT"), lost("LOST_DATABASE_FORMAT"));
    let mut shards = Shards::new();
    for entry in setting(variable).unwrap_or_default().split(';') {
        if entry.trim().is_empty() {
            continue;
        }
        // Not quoted in the error: it holds a password.
        let (name, url) = entry
            .split_once('=')
            .with_context(|| format!("{variable} must be a list like shard-1=postgres://..."))?;
        let (name, url) = (name.trim().to_string(), url.trim());
        if shards.iter().any(|shard| shard.name == name) {
            bail!("{variable} names {name} twice");
        }
        let lost = if host.is_some() || database.is_some() {
            let url = elsewhere(url, host.as_deref(), database.as_deref())
                .with_context(|| format!("the address of {name} has no host or no database"))?;
            Some(connect(&format!("{name} as it was"), &url)?)
        } else {
            None
        };
        shards.push(ShardToSettle {
            database: connect(&name, url)?,
            name,
            lost,
        });
    }
    Ok(shards)
}

/// The same address with another host and database.
fn elsewhere(url: &str, host: Option<&str>, database: Option<&str>) -> Option<String> {
    let (login, place) = url.rsplit_once('@')?;
    let (address, name) = place.split_once('/')?;
    let (name, options) = match name.split_once('?') {
        Some((name, options)) => (name, format!("?{options}")),
        None => (name, String::new()),
    };
    let (old_host, port) = match address.rsplit_once(':') {
        Some((host, port)) => (host, format!(":{port}")),
        None => (address, String::new()),
    };
    if old_host.is_empty() || name.is_empty() {
        return None;
    }
    let host = host.unwrap_or("{}").replace("{}", old_host);
    let name = database.unwrap_or("{}").replace("{}", name);
    Some(format!("{login}@{host}{port}/{name}{options}"))
}

pub async fn run(command: &[&str]) -> Result<()> {
    let shards = databases()?;
    if shards.is_empty() && matches!(command, ["settle" | "check" | "release"]) {
        bail!("SHARD_OWNER_DATABASES is required\n\n{USAGE}");
    }
    let directory = match setting("DIRECTORY_OWNER_DATABASE_URL") {
        Some(url) => Some(connect("the directory", &url)?),
        None => None,
    };
    match command {
        ["settle"] => settle(&shards, directory.as_ref()).await,
        ["check"] => check(&shards, directory.as_ref()).await,
        ["release"] => release(&shards, directory.as_ref()).await,
        _ => bail!("{USAGE}"),
    }
}

async fn settle(shards: &Shards, directory: Option<&Database>) -> Result<()> {
    let key = setting("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64")
        .context("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 is required")?;
    let key =
        CommunicationEvidenceKey::from_base64(&key).map_err(|error| anyhow::anyhow!("{error}"))?;
    let gateways =
        Gateways::from_settings(environment_setting, &platform_auth::runtime_environment());

    let mut blocked = 0;
    for ShardToSettle {
        name,
        database,
        lost,
    } in shards
    {
        let restore = waiting(name, database).await?;
        let erased = database
            .erased_before_the_restore()
            .await
            .map_err(anyhow::Error::msg)?;
        let mut report = database
            .settle_after_restore(&Restore {
                restored_to: restore.restored_to,
                lost_until: restore.lost_until,
                lost: lost.as_ref(),
                erased: &erased,
                evidence_key: &key,
                gateways: Some(&gateways),
            })
            .await
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("settling {name}"))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "shard": name, "report": &report }))?
        );
        let blocking = blocking(&report);
        if blocking > 0 {
            blocked += blocking;
            continue;
        }
        without_persons(&mut report);
        database
            .note_restore_settled(restore.id, &report)
            .await
            .map_err(anyhow::Error::msg)?;
    }
    if let Some(directory) = directory {
        let restore = waiting("the directory", directory).await?;
        directory
            .note_restore_settled(restore.id, &json!({ "directory": true }))
            .await
            .map_err(anyhow::Error::msg)?;
    }
    if blocked > 0 {
        bail!("{blocked} entries of \"todo\" marked \"blocks\" have to be solved first; then repeat this command");
    }
    Ok(())
}

async fn check(shards: &Shards, directory: Option<&Database>) -> Result<()> {
    let named: Vec<(String, Database)> = shards
        .iter()
        .map(|shard| (shard.name.clone(), shard.database.clone()))
        .collect();
    let report = directory
        .unwrap_or(&shards[0].database)
        .check_directory(&named, true)
        .await
        .map_err(anyhow::Error::msg)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    let problems = report["problems"].as_array().map_or(0, Vec::len);
    if problems > 0 {
        bail!("{problems} problems that need a person: a shard was perhaps restored to another time or under another name");
    }
    for (name, database) in every(shards, directory) {
        // The command also serves for looking at a game that runs.
        if let Some(restore) = database
            .waiting_restore()
            .await
            .map_err(anyhow::Error::msg)?
        {
            database
                .note_restore_checked(restore.id)
                .await
                .map_err(anyhow::Error::msg)
                .with_context(|| name.to_string())?;
        }
    }
    Ok(())
}

async fn release(shards: &Shards, directory: Option<&Database>) -> Result<()> {
    let mut restores = Vec::new();
    for (name, database) in every(shards, directory) {
        // One that was released by an attempt that broke off is fine.
        let Some(restore) = database
            .waiting_restore()
            .await
            .map_err(anyhow::Error::msg)?
        else {
            println!("{name}: nothing to release");
            continue;
        };
        if !restore.is_settled || !restore.is_checked {
            bail!("{name}: run settle and check first");
        }
        restores.push((name, database, restore));
    }
    if let Some(first) = restores.first() {
        if let Some((name, ..)) = restores
            .iter()
            .find(|(_, _, restore)| hours_apart(restore.restored_to, first.2.restored_to))
        {
            bail!("{} and {name} were restored to different times", first.0);
        }
    }
    for (name, database, restore) in restores {
        database
            .release_restore(restore.id)
            .await
            .map_err(anyhow::Error::msg)?;
        println!("{name}: released. service-role.sh lets the services in again.");
    }
    Ok(())
}

fn every<'a>(
    shards: &'a Shards,
    directory: Option<&'a Database>,
) -> impl Iterator<Item = (&'a str, &'a Database)> {
    shards
        .iter()
        .map(|shard| (shard.name.as_str(), &shard.database))
        .chain(directory.map(|directory| ("the directory", directory)))
}

async fn waiting(name: &str, database: &Database) -> Result<platform_db::WaitingRestore> {
    database
        .waiting_restore()
        .await
        .map_err(anyhow::Error::msg)
        .with_context(|| name.to_string())?
        .with_context(|| {
            format!("{name} was not restored, or is released already; nothing was changed")
        })
}

/// A restore takes one moment for all; the dumps before an upgrade are made one
/// after the other.
fn hours_apart(one: SystemTime, other: SystemTime) -> bool {
    one.duration_since(other)
        .or_else(|_| other.duration_since(one))
        .is_ok_and(|between| between.as_secs() > 3600)
}

fn blocking(report: &Value) -> usize {
    report["todo"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["blocks"] == true)
        .count()
}

/// The report stays in the database for good, so it keeps numbers only.
fn without_persons(report: &mut Value) {
    if let Some(payments) = report["payments"]["imported"].as_object_mut() {
        payments.remove("orderIds");
    }
    for entry in report["todo"].as_array_mut().into_iter().flatten() {
        if let Some(entry) = entry.as_object_mut() {
            entry.retain(|key, _| {
                matches!(key.as_str(), "what" | "count" | "providers" | "failures")
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::elsewhere;

    #[test]
    fn the_lost_database_is_found_from_the_address() {
        let url = "postgres://postgres:p%40ss@database:5432/game?sslmode=require";
        assert_eq!(
            elsewhere(url, Some("x-{}-lost"), None).unwrap(),
            "postgres://postgres:p%40ss@x-database-lost:5432/game?sslmode=require"
        );
        assert_eq!(
            elsewhere("postgres://a:b@host/game", None, Some("{}_old")).unwrap(),
            "postgres://a:b@host/game_old"
        );
        assert!(elsewhere("postgres://a:b@host", Some("{}"), None).is_none());
    }
}
