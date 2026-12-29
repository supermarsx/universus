//! A sitter never obtains a session or learns the owner's credentials.
//! Only a deployment to another owned planet or entering vacation is possible.
use crate::{Database, FleetLaunchInput, FleetSourceKind, PremiumShopError as Error};
use rand::{rngs::OsRng, RngCore};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_postgres::Transaction;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum SittingAction {
    Invite {
        player: String,
    },
    Accept {
        code: String,
    },
    End {
        grant: i64,
    },
    Vacation {
        grant: i64,
    },
    Deploy {
        grant: i64,
        origin: i32,
        destination: i32,
        speed: i32,
        command: String,
    },
}

const DENIED: Error = Error::Conflict("sitting_unavailable");

pub(crate) async fn authorize(
    tx: &Transaction<'_>,
    grant: i64,
    actor: i32,
    owner: i32,
    deploy: bool,
) -> Result<bool, tokio_postgres::Error> {
    // Check expiry and revocation in the transaction which actually moves ships or pauses play.
    Ok(tx.execute("UPDATE player_sitting g SET deployments=deployments+$4::boolean::int,
        vacations=vacations+(NOT $4)::int WHERE g.id=$1 AND g.sitter_id=$2 AND g.owner_id=$3
        AND g.accepted_at IS NOT NULL AND sitting_open(g)
        AND fair_play_value(g.universe_id,CASE WHEN $4 THEN 'sitting_deploy' ELSE 'sitting_vacation' END)::boolean
        AND NOT universe_is_held(g.universe_id)",&[&grant,&actor,&owner,&deploy]).await?==1)
}

impl Database {
    pub async fn sitting(&self, user: i32, action: Option<SittingAction>) -> Result<Value, Error> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| Error::Database(e.to_string()))?;
        let tx = client.transaction().await?;
        if let Some(SittingAction::End { grant }) = action {
            let n=tx.execute("UPDATE player_sitting SET ended_at=clock_timestamp(),token_hash=NULL WHERE id=$1
            AND (owner_id=$2 OR sitter_id=$2) AND ended_at IS NULL",&[&grant,&user]).await?;
            if n != 1 {
                return Err(DENIED);
            }
            tx.commit().await?;
            return Ok(json!({"ended":true}));
        }
        let row = tx
            .query_opt(
                "SELECT u.universe_id,sitting_player(u) AS eligible,
         fair_play_value(u.universe_id,'sitting_enabled')::boolean AS enabled,
         fair_play_value(u.universe_id,'sitting_hours')::int AS hours,
         fair_play_value(u.universe_id,'sitting_cooldown_days')::int AS cooldown,
         fair_play_value(u.universe_id,'sitting_vacation')::boolean AS vacation,
         fair_play_value(u.universe_id,'sitting_deploy')::boolean AS deploy
         FROM users u WHERE u.id=$1",
                &[&user],
            )
            .await?
            .ok_or(DENIED)?;
        let world: i64 = row.get("universe_id");
        let hours: i32 = row.get("hours");
        let cooldown: i32 = row.get("cooldown");
        let enabled: bool = row.get("enabled");
        let eligible: bool = row.get("eligible");
        let deploy: bool = row.get("deploy");
        let vacation: bool = row.get("vacation");
        if action.is_some() && (!enabled || !eligible) {
            return Err(DENIED);
        }
        match action {
            None => {
                let grants=tx.query("SELECT g.id,owner_id,sitter_id,peer.username,accepted_at IS NOT NULL,
                extract(epoch FROM least(expires_at,g.created_at+make_interval(hours=>$2)))::bigint,
                g.vacations,g.deployments,sitting_open(g)
                FROM player_sitting g JOIN users peer ON peer.id=CASE WHEN owner_id=$1 THEN sitter_id ELSE owner_id END
                WHERE (owner_id=$1 OR (sitter_id=$1 AND accepted_at IS NOT NULL)) AND g.ended_at IS NULL
                AND g.expires_at>now() AND g.universe_id=$3",&[&user,&hours,&world]).await?;
                let mut list = Vec::new();
                for g in grants {
                    let owner: i32 = g.get(1);
                    let mut sites = Vec::new();
                    let active = g.get::<_, bool>(8) && g.get::<_, bool>(4);
                    if active && owner != user && deploy {
                        sites=tx.query("SELECT id,galaxy,system,position FROM planets WHERE user_id=$1 AND universe_id=$2 ORDER BY id",&[&owner,&world]).await?
                    .iter().map(|p|json!({"id":p.get::<_,i32>(0),"galaxy":p.get::<_,i32>(1),"system":p.get::<_,i32>(2),"position":p.get::<_,i32>(3)})).collect();
                    }
                    list.push(json!({"id":g.get::<_,i64>(0),"owner":owner==user,"peer":g.get::<_,String>(3),"active":active,
                   "until":g.get::<_,i64>(5),"vacations":g.get::<_,i32>(6),"deployments":g.get::<_,i32>(7),"sites":sites}));
                }
                return Ok(
                    json!({"enabled":enabled,"eligible":eligible,"hours":hours,"cooldown":cooldown,"vacation":vacation,"deploy":deploy,"grants":list}),
                );
            }
            Some(SittingAction::Invite { player }) => {
                let sitter:i32=tx.query_opt("SELECT id FROM users p WHERE lower(p.username)=lower($1) AND p.universe_id=$2 AND p.id<>$3 AND sitting_player(p)",&[&player.trim(),&world,&user]).await?.ok_or(DENIED)?.get(0);
                tx.query(
                    "SELECT id FROM users WHERE id IN ($1,$2) ORDER BY id FOR NO KEY UPDATE",
                    &[&user, &sitter],
                )
                .await?;
                if tx.query_one("SELECT EXISTS(SELECT FROM player_sitting WHERE
                (owner_id=$1 AND accepted_at IS NOT NULL AND LEAST(expires_at,coalesce(ended_at,expires_at))+make_interval(days=>$3)>now())
                OR (ended_at IS NULL AND expires_at>now() AND (owner_id IN ($1,$2) OR (accepted_at IS NOT NULL AND sitter_id IN ($1,$2)))))",&[&user,&sitter,&cooldown]).await?.get::<_,bool>(0){
                return Err(Error::Conflict("sitting_busy"));
            }
                let mut bytes = [0u8; 16];
                OsRng.fill_bytes(&mut bytes);
                let code = format!("{:032x}", u128::from_le_bytes(bytes));
                let digest = Sha256::digest(code.as_bytes()).to_vec();
                tx.execute("INSERT INTO player_sitting(universe_id,owner_id,sitter_id,token_hash,expires_at)
              VALUES($1,$2,$3,$4,clock_timestamp()+make_interval(hours=>$5))",&[&world,&user,&sitter,&digest,&hours]).await?;
                tx.commit().await?;
                return Ok(json!({"code":code}));
            }
            Some(SittingAction::Accept { code }) => {
                if code.len() != 32 {
                    return Err(DENIED);
                }
                let digest = Sha256::digest(code.as_bytes()).to_vec();
                tx.query_one(
                    "SELECT id FROM users WHERE id=$1 FOR NO KEY UPDATE",
                    &[&user],
                )
                .await?;
                let n=tx.execute("UPDATE player_sitting g SET token_hash=NULL,accepted_at=clock_timestamp()
              WHERE token_hash=$1 AND sitter_id=$2 AND universe_id=$3 AND accepted_at IS NULL AND sitting_open(g)
              AND NOT EXISTS(SELECT FROM player_sitting other WHERE other.id<>g.id AND (other.owner_id=$2 OR other.sitter_id=$2)
                AND other.accepted_at IS NOT NULL AND sitting_open(other))",&[&digest,&user,&world]).await?;
                if n != 1 {
                    return Err(DENIED);
                }
                tx.commit().await?;
            }
            Some(task) => {
                let grant = match &task {
                    SittingAction::Deploy { grant, .. } | SittingAction::Vacation { grant } => {
                        *grant
                    }
                    _ => return Err(DENIED),
                };
                let owner:i32=tx.query_opt("SELECT owner_id FROM player_sitting g WHERE id=$1 AND sitter_id=$2 AND universe_id=$3 AND accepted_at IS NOT NULL AND sitting_open(g)",&[&grant,&user,&world]).await?.ok_or(DENIED)?.get(0);
                tx.commit().await?;
                drop(client);
                let owner_id = owner.to_string();
                if let SittingAction::Deploy {
                    origin,
                    destination,
                    speed,
                    command,
                    ..
                } = task
                {
                    if !deploy
                        || origin == destination
                        || command.len() != 32
                        || !command.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return Err(DENIED);
                    }
                    let sites = self
                        .gameplay_planets_for_user(&owner_id)
                        .await
                        .map_err(Error::Database)?;
                    let from = sites
                        .iter()
                        .find(|p| p.id == origin.to_string())
                        .ok_or(DENIED)?;
                    let to = sites
                        .iter()
                        .find(|p| p.id == destination.to_string())
                        .ok_or(DENIED)?;
                    let ships = from
                        .ships
                        .iter()
                        .filter(|(k, n)| {
                            **n > 0 && !matches!(k.as_str(), "solar_satellite" | "excavator")
                        })
                        .map(|(k, n)| (k.clone(), *n))
                        .collect();
                    let input = FleetLaunchInput {
                        user_id: owner_id,
                        universe_id: world,
                        command_id: format!("sit-{grant}-{command}"),
                        mission_type: "deploy".into(),
                        source_kind: FleetSourceKind::Planet,
                        origin_planet_id: from.id.clone(),
                        origin_moon_id: None,
                        target_kind: "planet".into(),
                        target_galaxy: to.galaxy,
                        target_system: to.system,
                        target_position: to.position,
                        acs_group_id: None,
                        ships,
                        cargo_metal: 0,
                        cargo_crystal: 0,
                        cargo_deuterium: 0,
                        speed_percent: speed,
                        hold_seconds: 0,
                    };
                    self.launch_with_sitter(input, Some((grant, user)))
                        .await
                        .map_err(|_| Error::Conflict("sitting_fleet"))?;
                } else {
                    self.vacation_with_sitter(&owner_id, None, Some((grant, user)))
                        .await
                        .map_err(|_| Error::Conflict("sitting_vacation"))?;
                }
            }
        }
        Ok(json!({"ok":true}))
    }
}
