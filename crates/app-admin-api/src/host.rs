//! What the command `universus` asks this service on the server itself. Every
//! answer is one line of JSON; a refusal is `{"error": "<code>"}` and ends with 1.
//! The rules, the transaction and the audit entry are in `platform_db`.

use anyhow::{Context, Result};
use platform_db::{
    CommunicationEvidenceKey, Database, StaffError, UniverseCreateInput, UniverseRow,
};
use serde_json::{json, Value};

use crate::{database, database_of, shards};

pub const USAGE: &str = "\
For the command universus, answered in JSON:

  staff list|roles|address|rotate-address|allow-all-addresses --json
  staff superadmin|code|reset-second-factor <username> --json
  staff grant <username> <role> [<universe>] --json
  staff revoke <username> <role> --json
  player show|verify-email <username> --json
  universe list --json
  universe create <name> <speed> <open|closed> <online|creating> [<server>] --json";

/// `None`: not a command for here.
pub async fn run(command: &[&str]) -> Option<Result<()>> {
    let [command @ .., "--json"] = command else {
        return None;
    };
    let answer = match answer(command).await? {
        Ok(answer) => answer,
        Err(error) => {
            let code = error
                .chain()
                .find_map(|cause| cause.downcast_ref::<StaffError>())
                .map_or("failed", StaffError::code);
            println!("{}", json!({ "error": code }));
            return Some(Err(error));
        }
    };
    println!("{answer}");
    Some(Ok(()))
}

async fn answer(command: &[&str]) -> Option<Result<Value>> {
    Some(match command {
        ["staff", "list"] => list().await,
        ["staff", "roles"] => roles().await,
        ["staff", "address"] => address(false).await,
        ["staff", "rotate-address"] => address(true).await,
        ["staff", "allow-all-addresses"] => allow_all().await,
        ["staff", action @ ("superadmin" | "code" | "reset-second-factor"), name] => {
            code(action, name).await
        }
        ["staff", "grant", name, role] => grant(name, role, None).await,
        ["staff", "grant", name, role, universe] => grant(name, role, Some(universe)).await,
        ["staff", "revoke", name, role] => revoke(name, role).await,
        ["player", "show", name] => show(name).await,
        ["player", "verify-email", name] => verify(name).await,
        ["universe", "list"] => universes().await,
        ["universe", "create", name, speed, open, state] => {
            create(name, speed, open, state, None).await
        }
        ["universe", "create", name, speed, open, state, server] => {
            create(name, speed, open, state, Some(server)).await
        }
        _ => return None,
    })
}

async fn list() -> Result<Value> {
    let mut staff = Vec::new();
    for shard in shards()?.shards() {
        for grant in shard.database().list_staff_grants().await? {
            staff.push(json!({
                "username": grant.username,
                "account": grant.user_id,
                "server": shard.shard_id(),
                "role": grant.role,
                "universe": grant.universe_id,
                "expiresAtUnix": grant.expires_at_unix,
                "expired": grant.expired,
                "secondFactorApproved": grant.factor_approved,
            }));
        }
    }
    Ok(json!({ "staff": staff }))
}

async fn roles() -> Result<Value> {
    let roles = database().await?.list_staff_roles().await?;
    Ok(json!({ "roles": roles.iter().map(|role| json!({
        "name": role.name, "description": role.description, "holders": role.holders,
    })).collect::<Vec<_>>() }))
}

async fn address(renew: bool) -> Result<Value> {
    let database = database().await?;
    let slug = if renew {
        let slug = database.host_rotate_admin_site_address().await?;
        app_admin_api::site_address::sign_out_elsewhere(&shards()?)
            .await
            .context("the address is new, but not everybody is signed out; repeat this")?;
        slug
    } else {
        database.host_admin_site_address().await?
    };
    let site = crate::site_of(&slug);
    Ok(
        json!({ "path": format!("/{slug}"), "ownPort": site.own_port, "sharedPort": site.shared_port }),
    )
}

async fn allow_all() -> Result<Value> {
    database().await?.host_clear_allowed_networks().await?;
    Ok(json!({ "allowed": "all" }))
}

async fn code(action: &str, name: &str) -> Result<Value> {
    let database = database_of(name).await?;
    let code = match action {
        "superadmin" => database.host_make_superadmin(name).await?,
        "code" => database.host_issue_activation_code(name).await?,
        _ => database.host_reset_second_factor(name).await?,
    };
    Ok(json!({ "username": name, "code": code, "validSeconds": 3600 }))
}

async fn grant(name: &str, role: &str, universe: Option<&str>) -> Result<Value> {
    let universe_id = universe
        .map(|id| id.parse().map_err(|_| StaffError::Invalid("universe_id")))
        .transpose()?;
    let database = database_of(name).await?;
    let id = database.host_grant_role(name, role, universe_id).await?;
    Ok(json!({ "username": name, "role": role, "universe": universe_id, "grant": id }))
}

async fn revoke(name: &str, role: &str) -> Result<Value> {
    let taken = database_of(name)
        .await?
        .host_revoke_role(name, role)
        .await?;
    Ok(json!({ "username": name, "role": role, "taken": taken }))
}

async fn show(name: &str) -> Result<Value> {
    let player = database_of(name).await?.host_player(name).await?;
    Ok(json!({
        "account": player.user_id,
        "username": player.username,
        "universe": player.universe_id,
        "email": player.masked_email,
        "emailVerified": player.email_verified,
        "verificationDueAtUnix": player.verification_due_at_unix,
        "banned": player.is_banned,
        "bot": player.is_bot,
        "registeredAtUnix": player.registered_at_unix,
        "roles": player.roles,
    }))
}

async fn verify(name: &str) -> Result<Value> {
    let key = std::env::var("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64")
        .context("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 is required")?;
    let key =
        CommunicationEvidenceKey::from_base64(&key).map_err(|error| anyhow::anyhow!("{error}"))?;
    let changed = database_of(name)
        .await?
        .host_verify_email(name, &key)
        .await?;
    Ok(json!({ "username": name, "changed": changed }))
}

fn universe_json(universe: &UniverseRow, server: &str) -> Value {
    json!({
        "id": universe.id,
        "name": universe.name,
        "state": universe.state.as_str(),
        "speed": universe.speed,
        "registrationOpen": universe.registration_open,
        "players": universe.player_count,
        "server": server,
    })
}

async fn universes() -> Result<Value> {
    let mut universes = Vec::new();
    for shard in shards()?.shards() {
        for universe in shard
            .database()
            .list_universes()
            .await
            .map_err(StaffError::Database)?
        {
            universes.push(universe_json(&universe, shard.shard_id()));
        }
    }
    Ok(json!({ "universes": universes }))
}

async fn create(
    name: &str,
    speed: &str,
    open: &str,
    state: &str,
    server: Option<&str>,
) -> Result<Value> {
    let input = UniverseCreateInput {
        name: name.to_string(),
        speed: speed.parse().map_err(|_| StaffError::Invalid("speed"))?,
        registration_open: match open {
            "open" => true,
            "closed" => false,
            _ => return Err(StaffError::Invalid("registration").into()),
        },
        seed: None,
    };
    let online = match state {
        "online" => true,
        "creating" => false,
        _ => return Err(StaffError::Invalid("state").into()),
    };
    let router = shards()?;
    let shard = match server {
        None => router.shards().first(),
        Some(id) => router.shards().iter().find(|shard| shard.shard_id() == id),
    }
    .ok_or(StaffError::Invalid("shard_unknown"))?;
    if router
        .shard_is_draining(shard.shard_id())
        .await
        .map_err(|error| StaffError::Database(error.to_string()))?
    {
        return Err(StaffError::Conflict("shard_draining").into());
    }
    let database: &Database = shard.database();
    let universe = database.host_create_universe(&input, online).await?;
    // It exists now. If this fails, the sharding worker enters it.
    let entered = router
        .enter_new_universe(universe.id, shard.shard_id())
        .await
        .is_ok();
    let mut answer = universe_json(&universe, shard.shard_id());
    answer["inDirectory"] = json!(entered);
    Ok(answer)
}
