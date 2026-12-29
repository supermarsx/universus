//! Joint attacks: opening a group, invitations, and what its players may see
//! (ACS-001 to ACS-012). Joining and the battle are in `fleet`.

use game_acs::latest_arrival;
use tokio_postgres::Transaction;

use crate::fleet::acs::{ensure_verified, group_id_from};
use crate::fleet::config::load_fleet_server_config;
use crate::fleet::launch::{alliance_rule_error, lock_account, lock_players, require_attack_age};
use crate::fleet::notices::{append_fleet_event, notify_player, Notice, NoticeSubject};
use crate::fleet::types::{map_fleet_db_error, parse_i32};
use crate::{
    alliance_attack_rule, player_has_blocked, AttackRule, BlockArea, Database, DbResult,
    FleetSettings, FleetWriteError,
};

/// The same words for every reason, so that a block stays private (MSG-005).
const CANNOT_INVITE: &str = "this player cannot be invited";

/// A player in a joint attack, as the others may see it: no ships and no cargo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcsMemberView {
    /// `None` for an erased account.
    pub user_id: Option<i32>,
    pub username: Option<String>,
    pub leads: bool,
    /// `false` once the fleet has turned round or the battle is over.
    pub taking_part: bool,
    /// Only for the reader's own fleet.
    pub own_fleet_id: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcsInvitationView {
    pub user_id: Option<i32>,
    pub username: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcsGroupView {
    pub id: i32,
    /// `forming`, `completed` or `cancelled`.
    pub status: String,
    /// `leader`, `member` or `invited`.
    pub role: String,
    pub target_kind: String,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    pub now_unix: i64,
    pub arrives_at_unix: i64,
    /// The latest time a fleet that starts now may arrive (ACS-004).
    pub latest_arrival_unix: i64,
    pub max_participants: i32,
    pub members: Vec<AcsMemberView>,
    /// Only for the leader.
    pub invitations: Vec<AcsInvitationView>,
}

#[derive(Clone)]
pub struct AcsGroupRow {
    pub id: i64,
    pub mission_type: String,
    pub target_galaxy: i32,
    pub target_system: i32,
    pub target_position: i32,
    pub member_count: i32,
    pub departure_window_start: String,
    pub departure_window_end: String,
    pub notes: Option<String>,
}

const ACS_GROUP_SELECT: &str = "SELECT
        acs.id::BIGINT AS id,
        acs.mission_type,
        acs.target_galaxy,
        acs.target_system,
        acs.target_position,
        TO_CHAR(acs.departure_window_start::TIMESTAMPTZ AT TIME ZONE 'UTC',
                'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS departure_window_start,
        TO_CHAR(acs.departure_window_end::TIMESTAMPTZ AT TIME ZONE 'UTC',
                'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS departure_window_end,
        acs.notes,
        (SELECT COUNT(*) FROM acs_group_members AS member
         WHERE member.group_id = acs.id)::INTEGER AS member_count
 FROM acs_groups AS acs";

/// A locked group that may still change.
struct OpenGroup {
    id: i32,
    leader: Option<i32>,
    target: (String, i32, i32, i32),
    arrives_at_unix: i64,
}

/// Lock a group. Always the first lock.
async fn lock_group(
    transaction: &Transaction<'_>,
    universe_id: i64,
    group_id: i32,
) -> Result<OpenGroup, FleetWriteError> {
    let row = transaction
        .query_opt(
            "SELECT id, target_kind, target_galaxy, target_system, target_position,
                    unix_seconds(rendezvous_at) AS arrives_at,
                    status = 'forming' AND rendezvous_at > clock_timestamp() AS open
             FROM acs_groups
             WHERE id = $1 AND universe_id = $2 AND rendezvous_at IS NOT NULL
             FOR UPDATE",
            &[&group_id, &universe_id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or(FleetWriteError::NotFound)?;
    let leader = transaction
        .query_opt(LEADER, &[&group_id])
        .await
        .map_err(map_fleet_db_error)?
        .map(|row| row.get("user_id"));
    Ok(OpenGroup {
        id: group_id,
        leader: leader.filter(|_| row.get("open")),
        target: (
            row.get("target_kind"),
            row.get("target_galaxy"),
            row.get("target_system"),
            row.get("target_position"),
        ),
        arrives_at_unix: row.get("arrives_at"),
    })
}

/// ACS-007: the earliest member whose fleet is still on its way.
const LEADER: &str = "SELECT member.user_id FROM acs_group_members AS member
    JOIN fleets AS fleet ON fleet.id = member.fleet_id AND fleet.status = 'outbound'
    WHERE member.group_id = $1 ORDER BY member.joined_at, member.id LIMIT 1";

/// Groups a player belongs to or has an open invitation for, and nobody else's.
const VISIBLE_GROUPS: &str =
    "SELECT acs.id, acs.universe_id, acs.status, acs.target_kind, acs.target_galaxy,
        acs.target_system, acs.target_position, acs.max_participants,
        unix_seconds(acs.rendezvous_at) AS arrives_at,
        unix_seconds(statement_timestamp()) AS now,
        unix_seconds(play_unpaused_deadline(u.play_hours,statement_timestamp(),acs.rendezvous_at)) AS virtual_arrival,
        (u.play_hours->>'pauseGameplay') IS NOT DISTINCT FROM 'true' AS paused_clock,
        own.id IS NOT NULL AS is_member
    FROM acs_groups AS acs JOIN universes u ON u.id=acs.universe_id
    LEFT JOIN acs_group_members AS own ON own.group_id = acs.id AND own.user_id = $2
    WHERE acs.universe_id = $1 AND acs.rendezvous_at IS NOT NULL
      AND (own.id IS NOT NULL OR EXISTS (
          SELECT 1 FROM acs_invitations
          WHERE group_id = acs.id AND user_id = $2 AND status = 'open'))";

impl Database {
    /// Effective controls for the signed-in universe. Orders check again in their transaction.
    pub async fn acs_settings(&self, universe_id: i64) -> DbResult<FleetSettings> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        crate::config::load_balance_for(&**client, Some(universe_id))
            .await
            .map(|settings| settings.fleet)
            .map_err(|e| e.to_string())
    }

    /// Open a joint attack from an attack that is on its way (ACS-001). Asking
    /// again for the same fleet gives the same group.
    pub async fn open_acs_group(
        &self,
        user_id: &str,
        universe_id: i64,
        fleet_id: &str,
    ) -> Result<i32, FleetWriteError> {
        let user_id = parse_i32(user_id)?;
        let fleet_id = parse_i32(fleet_id).map_err(|_| FleetWriteError::NotFound)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        let fleet = transaction
            .query_opt(
                "SELECT mission_type, acs_group_id, phase_generation,
                        status = 'outbound' AND arrives_at > clock_timestamp() AS under_way
                 FROM fleets WHERE id = $1 AND user_id = $2 AND universe_id = $3 FOR UPDATE",
                &[&fleet_id, &user_id, &universe_id],
            )
            .await
            .map_err(map_fleet_db_error)?
            .ok_or(FleetWriteError::NotFound)?;
        lock_account(&transaction, user_id, universe_id).await?;
        ensure_verified(&transaction, user_id).await?;
        let mission = fleet.get::<_, String>("mission_type");
        if !fleet.get::<_, bool>("under_way") {
            return refuse("only a fleet that is on its way can open a joint attack");
        }
        if let (Some(group_id), "acs_attack") = (fleet.get("acs_group_id"), mission.as_str()) {
            return Ok(group_id);
        }
        require_attack_age(&transaction, user_id).await?;
        if mission != "attack" {
            return refuse("only an attack can become a joint attack");
        }
        let rules = load_fleet_server_config(&transaction, universe_id)
            .await?
            .rules;
        rules.require_joint_attack()?;
        let max_participants = rules.acs_max_participants;
        // The alliance is left out: the group outlives it if it is dissolved.
        let group_id = transaction
            .query_one(
                "INSERT INTO acs_groups
                    (creator_id, universe_id, mission_type, target_kind, target_galaxy,
                     target_system, target_position, status, max_participants, rendezvous_at,
                     departure_window_start, departure_window_end)
                 SELECT user_id, universe_id, 'attack', target_kind, target_galaxy,
                        target_system, target_position, 'forming', $2, arrives_at,
                        now() AT TIME ZONE 'UTC', arrives_at AT TIME ZONE 'UTC'
                 FROM fleets WHERE id = $1 RETURNING id",
                &[&fleet_id, &max_participants],
            )
            .await
            .map_err(map_fleet_db_error)?
            .get::<_, i32>("id");
        transaction
            .execute(
                "UPDATE fleets SET mission_type = 'acs_attack', acs_group_id = $2 WHERE id = $1",
                &[&fleet_id, &group_id],
            )
            .await
            .map_err(map_fleet_db_error)?;
        transaction
            .execute(
                "INSERT INTO acs_group_members (group_id, user_id, universe_id, fleet_id)
                 VALUES ($1, $2, $3, $4)",
                &[&group_id, &user_id, &universe_id, &fleet_id],
            )
            .await
            .map_err(map_fleet_db_error)?;
        append_fleet_event(
            &transaction,
            universe_id,
            fleet_id,
            "acs:opened",
            "joint_attack_opened",
            fleet.get("phase_generation"),
            Some(user_id),
            serde_json::json!({"groupId": group_id}),
        )
        .await?;
        transaction.commit().await.map_err(map_fleet_db_error)?;
        Ok(group_id)
    }

    /// Invite a player by name. Only the leader may, and only allies that could
    /// attack the target themselves.
    pub async fn invite_to_acs_group(
        &self,
        user_id: &str,
        universe_id: i64,
        group_id: &str,
        username: &str,
    ) -> Result<(), FleetWriteError> {
        let user_id = parse_i32(user_id)?;
        let group_id = group_id_from(group_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        let group = lock_group(&transaction, universe_id, group_id).await?;
        // Someone else's group is the same as none.
        if !is_visible(&transaction, universe_id, user_id, group_id).await? {
            return Err(FleetWriteError::NotFound);
        }
        if group.leader.is_none() {
            return refuse("the joint attack is over");
        }
        if group.leader != Some(user_id) {
            return refuse("only the leader of the joint attack can invite");
        }
        let rules = load_fleet_server_config(&transaction, universe_id)
            .await?
            .rules;
        rules.require_joint_attack()?;
        let name = username.trim();
        let invited = if name.is_empty() || name.contains('\0') {
            None
        } else {
            transaction
                .query_opt(
                    "SELECT id FROM users
                     WHERE LOWER(username) = LOWER($1) AND universe_id = $2
                       AND privacy_erased_at IS NULL",
                    &[&name, &universe_id],
                )
                .await
                .map_err(map_fleet_db_error)?
                .map(|row| row.get::<_, i32>("id"))
        };
        let Some(invited) = invited.filter(|invited| *invited != user_id) else {
            return refuse(CANNOT_INVITE);
        };
        lock_players(&transaction, &[user_id, invited]).await?;
        lock_account(&transaction, user_id, universe_id).await?;
        ensure_verified(&transaction, user_id).await?;
        require_attack_age(&transaction, user_id).await?;
        if !may_be_invited(&transaction, &group, universe_id, user_id, invited, &rules).await? {
            return refuse(CANNOT_INVITE);
        }
        let sent = transaction
            .query_one(
                "SELECT COUNT(*) AS sent,
                        MAX(status) FILTER (WHERE user_id = $2) AS answer
                 FROM acs_invitations WHERE group_id = $1",
                &[&group_id, &invited],
            )
            .await
            .map_err(map_fleet_db_error)?;
        match sent.get::<_, Option<String>>("answer").as_deref() {
            Some("open") => return Ok(()),
            Some("accepted" | "declined") => return refuse("this player has already answered"),
            _ => {}
        }
        if sent.get::<_, i64>("sent") >= rules.acs_max_invitations {
            return refuse("this joint attack has sent all its invitations");
        }
        // One that was withdrawn when somebody left the alliance can be renewed.
        transaction
            .execute(
                "INSERT INTO acs_invitations (group_id, user_id, invited_by) VALUES ($1, $2, $3)
                 ON CONFLICT (group_id, user_id) DO UPDATE
                     SET status = 'open', answered_at = NULL, invited_by = EXCLUDED.invited_by,
                         created_at = clock_timestamp()",
                &[&group_id, &invited, &user_id],
            )
            .await
            .map_err(map_fleet_db_error)?;
        let (kind, galaxy, system, position) = &group.target;
        notify_player(
            &transaction,
            Notice {
                user_id: invited,
                kind: "joint_attack_invitation",
                priority: 3,
                subject: NoticeSubject::JointAttack(group_id),
                metadata: serde_json::json!({
                    "event": "joint_attack_invitation",
                    "groupId": group_id,
                    "target": {"kind": kind, "galaxy": galaxy, "system": system,
                               "position": position},
                    "arrivesAt": group.arrives_at_unix
                }),
            },
        )
        .await?;
        transaction.commit().await.map_err(map_fleet_db_error)
    }

    pub async fn decline_acs_invitation(
        &self,
        user_id: &str,
        universe_id: i64,
        group_id: &str,
    ) -> Result<(), FleetWriteError> {
        let user_id = parse_i32(user_id)?;
        let group_id = group_id_from(group_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        lock_group(&transaction, universe_id, group_id).await?;
        let declined = transaction
            .execute(
                "UPDATE acs_invitations SET status = 'declined', answered_at = clock_timestamp()
                 WHERE group_id = $1 AND user_id = $2 AND status = 'open'",
                &[&group_id, &user_id],
            )
            .await
            .map_err(map_fleet_db_error)?;
        if declined != 1 {
            return Err(FleetWriteError::NotFound);
        }
        transaction.commit().await.map_err(map_fleet_db_error)
    }

    /// The joint attacks under way that concern this player.
    pub async fn acs_groups_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
    ) -> Result<Vec<AcsGroupView>, FleetWriteError> {
        let user_id = parse_i32(user_id)?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let rows = client
            .query(
                &format!(
                    "{VISIBLE_GROUPS} AND acs.status = 'forming'
                       AND EXISTS (SELECT 1 FROM fleets
                                   WHERE acs_group_id = acs.id AND status = 'outbound')
                     ORDER BY acs.rendezvous_at, acs.id"
                ),
                &[&universe_id, &user_id],
            )
            .await
            .map_err(map_fleet_db_error)?;
        let mut groups = Vec::with_capacity(rows.len());
        for row in &rows {
            groups.push(view_group(&client, row, user_id).await?);
        }
        Ok(groups)
    }

    /// One joint attack, if it concerns this player.
    pub async fn acs_group_for_user(
        &self,
        user_id: &str,
        universe_id: i64,
        group_id: &str,
    ) -> Result<Option<AcsGroupView>, FleetWriteError> {
        let user_id = parse_i32(user_id)?;
        let Ok(group_id) = group_id_from(group_id) else {
            return Ok(None);
        };
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let row = client
            .query_opt(
                &format!("{VISIBLE_GROUPS} AND acs.id = $3"),
                &[&universe_id, &user_id, &group_id],
            )
            .await
            .map_err(map_fleet_db_error)?;
        match row {
            Some(row) => view_group(&client, &row, user_id).await.map(Some),
            None => Ok(None),
        }
    }

    pub async fn list_acs_groups(&self) -> DbResult<Vec<AcsGroupRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(&format!("{ACS_GROUP_SELECT} ORDER BY acs.id"), &[])
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.iter().map(map_acs_group_row).collect())
    }

    pub async fn get_acs_group(&self, id: i64) -> DbResult<Option<AcsGroupRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                &format!("{ACS_GROUP_SELECT} WHERE acs.id = $1::BIGINT"),
                &[&id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.as_ref().map(map_acs_group_row))
    }
}

fn map_acs_group_row(row: &tokio_postgres::Row) -> AcsGroupRow {
    AcsGroupRow {
        id: row.get::<_, i64>("id"),
        mission_type: row.get::<_, String>("mission_type"),
        target_galaxy: row.get::<_, i32>("target_galaxy"),
        target_system: row.get::<_, i32>("target_system"),
        target_position: row.get::<_, i32>("target_position"),
        member_count: row.get::<_, i32>("member_count"),
        departure_window_start: row.get::<_, String>("departure_window_start"),
        departure_window_end: row.get::<_, String>("departure_window_end"),
        notes: row.get::<_, Option<String>>("notes"),
    }
}

fn refuse<T>(message: &str) -> Result<T, FleetWriteError> {
    Err(FleetWriteError::Invalid(message.to_string()))
}

async fn is_visible(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    group_id: i32,
) -> Result<bool, FleetWriteError> {
    transaction
        .query_opt(
            &format!("{VISIBLE_GROUPS} AND acs.id = $3"),
            &[&universe_id, &user_id, &group_id],
        )
        .await
        .map(|row| row.is_some())
        .map_err(map_fleet_db_error)
}

/// ACS-001, MSG-005 and the alliance rule of an attack. Protection and vacation
/// are checked when the player joins, because they change.
async fn may_be_invited(
    transaction: &Transaction<'_>,
    group: &OpenGroup,
    universe_id: i64,
    inviter: i32,
    invited: i32,
    rules: &FleetSettings,
) -> Result<bool, FleetWriteError> {
    if !rules.acs_ally(transaction, inviter, invited).await?
        || player_has_blocked(transaction, invited, inviter, BlockArea::Invitations)
            .await
            .map_err(map_fleet_db_error)?
    {
        return Ok(false);
    }
    let (_, galaxy, system, position) = &group.target;
    let target_owner = transaction
        .query_opt(
            "SELECT user_id FROM planets
             WHERE universe_id = $1 AND galaxy = $2 AND system = $3 AND position = $4",
            &[&universe_id, galaxy, system, position],
        )
        .await
        .map_err(map_fleet_db_error)?
        .map(|row| row.get::<_, i32>("user_id"));
    let Some(target_owner) = target_owner else {
        return Ok(false);
    };
    let member = transaction
        .query_opt(
            "SELECT id FROM acs_group_members WHERE group_id = $1 AND user_id = $2",
            &[&group.id, &invited],
        )
        .await
        .map_err(map_fleet_db_error)?
        .is_some();
    Ok(!member
        && target_owner != invited
        && alliance_attack_rule(transaction, invited, target_owner)
            .await
            .map_err(alliance_rule_error)?
            == AttackRule::Allowed)
}

async fn view_group(
    client: &deadpool_postgres::Client,
    row: &tokio_postgres::Row,
    reader: i32,
) -> Result<AcsGroupView, FleetWriteError> {
    let id = row.get::<_, i32>("id");
    let (now, arrives_at) = (row.get::<_, i64>("now"), row.get::<_, i64>("arrives_at"));
    let percent = crate::config::load_balance_for(&***client, Some(row.get("universe_id")))
        .await
        .map_err(|error| FleetWriteError::Database(error.to_string()))?
        .fleet
        .acs_max_delay_percent;
    let leader = client
        .query_opt(LEADER, &[&id])
        .await
        .map_err(map_fleet_db_error)?
        .map(|row| row.get::<_, i32>("user_id"));
    let members = client
        .query(
            "SELECT member.user_id, player.username,
                    player.privacy_erased_at IS NOT NULL AS erased,
                    COALESCE(fleet.status = 'outbound', FALSE) AS taking_part, member.fleet_id
             FROM acs_group_members AS member
             JOIN users AS player ON player.id = member.user_id
             LEFT JOIN fleets AS fleet ON fleet.id = member.fleet_id
             WHERE member.group_id = $1 ORDER BY member.joined_at, member.id",
            &[&id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .iter()
        .map(|row| {
            let user_id = row.get::<_, i32>("user_id");
            let known = !row.get::<_, bool>("erased");
            AcsMemberView {
                user_id: known.then_some(user_id),
                username: known.then(|| row.get("username")),
                leads: leader == Some(user_id),
                taking_part: row.get("taking_part"),
                own_fleet_id: row
                    .get::<_, Option<i32>>("fleet_id")
                    .filter(|_| user_id == reader),
            }
        })
        .collect();
    let invitations = if leader == Some(reader) {
        client
            .query(
                "SELECT invitation.user_id, player.username, invitation.status,
                        player.privacy_erased_at IS NOT NULL AS erased
                 FROM acs_invitations AS invitation
                 JOIN users AS player ON player.id = invitation.user_id
                 WHERE invitation.group_id = $1
                 ORDER BY invitation.created_at, invitation.id",
                &[&id],
            )
            .await
            .map_err(map_fleet_db_error)?
            .iter()
            .map(|row| {
                let known = !row.get::<_, bool>("erased");
                AcsInvitationView {
                    user_id: known.then(|| row.get("user_id")),
                    username: known.then(|| row.get("username")),
                    status: row.get("status"),
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let latest = latest_arrival(row.get("virtual_arrival"), now, percent);
    let latest_arrival_unix = if row.get::<_, bool>("paused_clock") {
        client
            .query_one(
                "SELECT unix_seconds(play_deadline(play_hours,to_timestamp($2::bigint),
             to_timestamp($3::bigint))) FROM universes WHERE id=$1",
                &[&row.get::<_, i64>("universe_id"), &now, &latest],
            )
            .await
            .map_err(map_fleet_db_error)?
            .get(0)
    } else {
        latest
    };
    Ok(AcsGroupView {
        id,
        status: row.get("status"),
        role: if leader == Some(reader) {
            "leader"
        } else if row.get("is_member") {
            "member"
        } else {
            "invited"
        }
        .to_string(),
        target_kind: row.get("target_kind"),
        galaxy: row.get("target_galaxy"),
        system: row.get("target_system"),
        position: row.get("target_position"),
        now_unix: now,
        arrives_at_unix: arrives_at,
        latest_arrival_unix,
        max_participants: row.get("max_participants"),
        members,
        invitations,
    })
}
