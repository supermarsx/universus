//! Joint attacks and joint defence: joining a group, and who takes part in a
//! battle (section 9 of the game rules).
//!
//! Lock order: the group, fleets by id, players by id, planet or moon. Whoever
//! needs a group takes it before anything else.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use game_acs::{latest_arrival, latest_departure};

use super::launch::{alliance_rule_error, AccountState};
use super::notices::tell_attack_is_over;
use super::types::{
    db_error_text, map_fleet_db_error, parse_i32, ClaimedMission, FleetLaunchInput,
    FleetMissionClaim, FleetWriteError,
};
use crate::cached::{Cached, Transaction};
use crate::{alliance_attack_rule, email_is_verified, AttackRule, DbResult, FleetSettings};

// Admission rules apply to new orders only. In-flight formations still resolve
// and can be recalled, even after a universe disables joint missions.
impl FleetSettings {
    pub(crate) fn require_joint_attack(&self) -> Result<(), FleetWriteError> {
        if self.acs_enabled && self.acs_attack_enabled {
            Ok(())
        } else {
            Err(FleetWriteError::Invalid(
                "joint attacks are disabled".into(),
            ))
        }
    }

    pub(crate) fn require_joint_defence(&self, seconds: i64) -> Result<(), FleetWriteError> {
        if !self.acs_enabled || !self.acs_defend_enabled {
            return Err(FleetWriteError::Invalid("joint defence is disabled".into()));
        }
        if seconds > self.acs_max_hold_seconds {
            return Err(FleetWriteError::Invalid(
                "the stay exceeds the joint defence limit".into(),
            ));
        }
        Ok(())
    }

    /// Disabling joint missions between pact partners never lets them attack
    /// each other. That remains an independent diplomacy rule.
    pub(crate) async fn acs_ally<C: tokio_postgres::GenericClient + Sync>(
        &self,
        client: &C,
        player: i32,
        other: i32,
    ) -> Result<bool, FleetWriteError> {
        Ok(
            match alliance_attack_rule(client, player, other)
                .await
                .map_err(alliance_rule_error)?
            {
                AttackRule::SameAlliance => true,
                AttackRule::Pact => self.acs_pacts_enabled,
                AttackRule::Allowed => false,
            },
        )
    }
}

/// The time at which a fleet arrives, with that of its group if it joins one.
pub(crate) struct Schedule {
    pub(crate) arrival: i64,
    pub(crate) generation: i32,
    pub(crate) latest_departure: Option<i64>,
}

fn joined_group(input: &FleetLaunchInput) -> Option<i32> {
    input
        .acs_group_id
        .filter(|_| input.mission_type == "acs_join")
}

pub(crate) async fn ensure_verified(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), FleetWriteError> {
    if email_is_verified(&**transaction, user_id)
        .await
        .map_err(map_fleet_db_error)?
    {
        Ok(())
    } else {
        Err(FleetWriteError::EmailUnverified)
    }
}

/// Before the players are locked: a battle takes the group and its fleets first.
pub(crate) async fn lock_group_to_join(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
) -> Result<(), FleetWriteError> {
    let Some(group_id) = joined_group(input) else {
        return Ok(());
    };
    transaction
        .query(
            "SELECT id FROM acs_groups WHERE id = $1 AND universe_id = $2 FOR UPDATE",
            &[&group_id, &input.universe_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    transaction
        .query(
            "SELECT id FROM fleets WHERE acs_group_id = $1 AND status = 'outbound'
             ORDER BY id FOR UPDATE",
            &[&group_id],
        )
        .await
        .map(|_| ())
        .map_err(map_fleet_db_error)
}

/// Whether this player may join the group now. The rules of an attack come on top.
pub(crate) async fn validate_join(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
    rules: &FleetSettings,
) -> Result<(), FleetWriteError> {
    rules.require_joint_attack()?;
    let refused = |message: &str| Err(FleetWriteError::Invalid(message.to_string()));
    let Some(group_id) = input.acs_group_id else {
        return refused("a fleet that joins an attack must name the group");
    };
    let group = transaction
        .query_opt(
            "SELECT acs.target_kind, acs.target_galaxy, acs.target_system, acs.target_position,
                    acs.max_participants,
                    acs.status = 'forming' AND acs.rendezvous_at > clock_timestamp() AS open,
                    (SELECT COUNT(*) FROM fleets
                     WHERE acs_group_id = acs.id AND status = 'outbound') AS taking_part,
                    invitation.invited_by
             FROM acs_groups AS acs
             JOIN acs_invitations AS invitation
               ON invitation.group_id = acs.id AND invitation.user_id = $3
              AND invitation.status = 'open'
             WHERE acs.id = $1 AND acs.universe_id = $2",
            &[&group_id, &account.universe_id, &account.user_id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or(FleetWriteError::NotFound)?;
    ensure_verified(transaction, account.user_id).await?;
    if (
        group.get::<_, String>("target_kind").as_str(),
        group.get::<_, i32>("target_galaxy"),
        group.get::<_, i32>("target_system"),
        group.get::<_, i32>("target_position"),
    ) != (
        input.target_kind.as_str(),
        input.target_galaxy,
        input.target_system,
        input.target_position,
    ) {
        return refused("the group attacks another target");
    }
    let taking_part = group.get::<_, i64>("taking_part");
    if !group.get::<_, bool>("open") || taking_part == 0 {
        return refused("the joint attack is over");
    }
    if taking_part >= i64::from(group.get::<_, i32>("max_participants")) {
        return refused("the joint attack is full");
    }
    if !rules
        .acs_ally(&**transaction, account.user_id, group.get("invited_by"))
        .await?
    {
        return refused("you are no longer allied with the player who invited you");
    }
    Ok(())
}

/// Align a joining fleet with its group, and the group with the fleet if that is
/// slower (ACS-003, ACS-004). Other fleets arrive as they fly.
pub(crate) async fn join_schedule(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    departure: i64,
    own_arrival: i64,
) -> Result<Schedule, FleetWriteError> {
    let Some(group_id) = joined_group(input) else {
        return Ok(Schedule {
            arrival: own_arrival,
            generation: 0,
            latest_departure: None,
        });
    };
    let percent = crate::config::load_balance_for(&**transaction, Some(input.universe_id))
        .await
        .map_err(|error| FleetWriteError::Database(error.to_string()))?
        .fleet
        .acs_max_delay_percent;
    let group = transaction
        .query_one(
            "SELECT unix_seconds(play_unpaused_deadline(u.play_hours, to_timestamp($2::bigint),
                        g.rendezvous_at)) AS rendezvous, g.schedule_generation
             FROM acs_groups g JOIN universes u ON u.id=g.universe_id WHERE g.id = $1",
            &[&group_id, &departure],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let rendezvous = group.get::<_, i64>("rendezvous");
    let generation = group.get::<_, i32>("schedule_generation");
    if own_arrival > latest_arrival(rendezvous, departure, percent) {
        return Err(FleetWriteError::Invalid(format!(
            "the fleet is too slow: it would delay the group by more than {percent}% of the remaining time"
        )));
    }
    let latest = Some(latest_departure(
        rendezvous,
        own_arrival - departure,
        percent,
    ));
    if own_arrival <= rendezvous {
        return Ok(Schedule {
            arrival: rendezvous,
            generation,
            latest_departure: latest,
        });
    }
    let generation = generation + 1;
    let projected = transaction
        .query_one(
            "UPDATE acs_groups g
             SET rendezvous_at = moved.arrival,
                 departure_window_end = moved.arrival AT TIME ZONE 'UTC',
                 schedule_generation = $3
             FROM (SELECT id, play_deadline(play_hours,to_timestamp($4::bigint),
                         to_timestamp($2::bigint)) AS arrival FROM universes) moved
             WHERE g.id = $1 AND g.universe_id=moved.id
             RETURNING unix_seconds(g.rendezvous_at)",
            &[&group_id, &own_arrival, &generation, &departure],
        )
        .await
        .map_err(map_fleet_db_error)?
        .get::<_, i64>(0);
    transaction
        .execute(
            "UPDATE fleets
             SET arrives_at = moved.arrival,
                 arrival_time = moved.arrival AT TIME ZONE 'UTC',
                 returns_at = moved.arrival
                     + make_interval(secs => duration_seconds::DOUBLE PRECISION),
                 return_time = (moved.arrival
                     + make_interval(secs => duration_seconds::DOUBLE PRECISION))
                     AT TIME ZONE 'UTC',
                 phase_due_at = moved.arrival,
                 acs_schedule_generation = $3
             FROM (SELECT to_timestamp(($2::BIGINT)::DOUBLE PRECISION) AS arrival) AS moved
             WHERE acs_group_id = $1 AND status = 'outbound'",
            &[&group_id, &projected, &generation],
        )
        .await
        .map_err(map_fleet_db_error)?;
    Ok(Schedule {
        arrival: own_arrival,
        generation,
        latest_departure: latest,
    })
}

/// The invitation is used, and the player belongs to the group with this fleet.
pub(crate) async fn add_member(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
    fleet_id: i32,
) -> Result<(), FleetWriteError> {
    let answered = transaction
        .execute(
            "UPDATE acs_invitations SET status = 'accepted', answered_at = clock_timestamp()
             WHERE group_id = $1 AND user_id = $2 AND status = 'open'",
            &[&input.acs_group_id, &account.user_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    if answered != 1 {
        // Withdrawn since it was read: the player or the inviter left the alliance.
        return Err(FleetWriteError::NotFound);
    }
    transaction
        .execute(
            "INSERT INTO acs_group_members (group_id, user_id, universe_id, fleet_id)
             VALUES ($1, $2, $3, $4)",
            &[
                &input.acs_group_id,
                &account.user_id,
                &account.universe_id,
                &fleet_id,
            ],
        )
        .await
        .map(|_| ())
        .map_err(map_fleet_db_error)
}

/// The caller holds the owner of the planet, so two fleets cannot take the last
/// place together.
pub(crate) async fn check_holding_places(
    transaction: &Transaction<'_>,
    planet_id: i32,
    limit: i64,
) -> Result<(), FleetWriteError> {
    let holding = transaction
        .query_one(
            "SELECT COUNT(*) FROM fleets
             WHERE target_planet_id = $1 AND mission_type = 'acs_defend'
               AND status IN ('outbound', 'holding')",
            &[&planet_id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .get::<_, i64>(0);
    if holding < limit {
        Ok(())
    } else {
        Err(FleetWriteError::Invalid(format!(
            "{limit} fleets already hold there or are on their way"
        )))
    }
}

/// The fleets a claimed phase concerns, before they are locked.
pub(crate) struct Party {
    pub(crate) group_id: Option<i32>,
    pub(crate) fleet_ids: Vec<i32>,
}

/// Find the fleets of the battle that a claim leads to. It locks the group, so
/// that nobody joins from here on.
pub(crate) async fn find_party(
    transaction: &Transaction<'_>,
    claim: &FleetMissionClaim,
) -> DbResult<Party> {
    let mut party = Party {
        group_id: None,
        fleet_ids: vec![claim.fleet_id],
    };
    if claim.phase != "outbound" {
        return Ok(party);
    }
    let Some(fleet) = transaction
        .query_opt(
            "SELECT acs_group_id FROM fleets
             WHERE id = $1 AND mission_type IN ('attack', 'acs_attack', 'acs_join', 'destroy')",
            &[&claim.fleet_id],
        )
        .await
        .map_err(db_error_text)?
    else {
        return Ok(party);
    };
    party.group_id = fleet.get("acs_group_id");
    if party.group_id.is_some() {
        transaction
            .query(
                "SELECT id FROM acs_groups WHERE id = $1 FOR UPDATE",
                &[&party.group_id],
            )
            .await
            .map_err(db_error_text)?;
        // Earliest member first: the first of those still flying leads (ACS-007).
        let members = transaction
            .query(
                "SELECT fleet.id FROM acs_group_members AS member
                 JOIN fleets AS fleet ON fleet.id = member.fleet_id
                 WHERE member.group_id = $1 AND fleet.status = 'outbound'
                 ORDER BY member.joined_at, member.id",
                &[&party.group_id],
            )
            .await
            .map_err(db_error_text)?;
        party.fleet_ids = members.iter().map(|row| row.get("id")).collect();
        if !party.fleet_ids.contains(&claim.fleet_id) {
            party.fleet_ids.push(claim.fleet_id);
        }
    }
    party
        .fleet_ids
        .extend(holding_fleets(transaction, claim.fleet_id).await?);
    Ok(party)
}

/// Fleets that hold where this one arrives, and whose stay lasts beyond that
/// moment (ACS-008). After the loss of a moon its guests stand at the planet.
pub(crate) async fn holding_fleets(
    transaction: &Transaction<'_>,
    fleet_id: i32,
) -> DbResult<BTreeSet<i32>> {
    transaction
        .query(
            "SELECT guest.id
             FROM fleets AS attack
             LEFT JOIN moons AS aim
               ON aim.id = attack.target_moon_id AND aim.destroyed_at IS NULL
             JOIN fleets AS guest
               ON guest.target_planet_id = attack.target_planet_id AND guest.status = 'holding'
              AND guest.mission_type = 'acs_defend'
             LEFT JOIN moons AS stand
               ON stand.id = guest.target_moon_id AND stand.destroyed_at IS NULL
             WHERE attack.id = $1 AND stand.id IS NOT DISTINCT FROM aim.id
               AND guest.phase_due_at > attack.arrives_at",
            &[&fleet_id],
        )
        .await
        .map(|rows| rows.iter().map(|row| row.get("id")).collect())
        .map_err(db_error_text)
}

/// Lock fleets with their ships in the order of their ids, and return them in
/// the order given. Those that have ended meanwhile are left out.
pub(crate) async fn lock_missions(
    transaction: &Transaction<'_>,
    fleet_ids: &[i32],
) -> DbResult<Vec<ClaimedMission>> {
    let [rows, ships] = transaction
        .query_together([
            (
                "SELECT id, universe_id, user_id, mission_type, status,
                    origin_kind, origin_planet_id, origin_moon_id,
                    target_kind, target_planet_id, target_moon_id, target_owner_id,
                    origin_galaxy, origin_system, origin_position,
                    target_galaxy, target_system, target_position, acs_group_id,
                    hold_seconds,
                    applied_cargo_multiplier_milli,
                    cargo_metal, cargo_crystal, cargo_deuterium,
                    CASE WHEN mission_type='acs_defend' THEN unix_seconds(CASE WHEN status='holding' THEN phase_due_at
                        ELSE play_deadline((SELECT play_hours FROM universes WHERE id=fleets.universe_id),
                             arrives_at,arrives_at+hold_seconds * interval '1 second') END)
                        ELSE 0::bigint END AS holds_until_unix,
                    phase_generation, claim_attempt, resolution_seed
             FROM fleets
             WHERE id = ANY($1) AND status IN ('outbound', 'holding', 'returning')
             ORDER BY id FOR UPDATE",
                &[&fleet_ids],
            ),
            (
                "SELECT fleet_id, ship_type, current_count FROM fleet_mission_ships
             WHERE fleet_id = ANY($1) ORDER BY fleet_id, ship_type FOR UPDATE",
                &[&fleet_ids],
            ),
        ])
        .await
        .map_err(db_error_text)?;
    let mut missions = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = row.get::<_, i32>("id");
        let resolution_seed: [u8; 32] = row
            .get::<_, Vec<u8>>("resolution_seed")
            .try_into()
            .map_err(|_| "fleet resolution seed is not exactly 32 bytes".to_string())?;
        missions.push(ClaimedMission {
            id,
            universe_id: row.get("universe_id"),
            user_id: row.get("user_id"),
            mission_type: row
                .get::<_, String>("mission_type")
                .parse()
                .map_err(|error: String| error)?,
            status: row.get("status"),
            origin_kind: row.get("origin_kind"),
            origin_planet_id: row.get("origin_planet_id"),
            origin_moon_id: row.get("origin_moon_id"),
            origin_galaxy: row.get("origin_galaxy"),
            origin_system: row.get("origin_system"),
            origin_position: row.get("origin_position"),
            target_kind: row
                .get::<_, String>("target_kind")
                .parse()
                .map_err(|error: String| error)?,
            target_planet_id: row.get("target_planet_id"),
            target_moon_id: row.get("target_moon_id"),
            target_owner_id: row.get("target_owner_id"),
            target_galaxy: row.get("target_galaxy"),
            target_system: row.get("target_system"),
            target_position: row.get("target_position"),
            acs_group_id: row.get("acs_group_id"),
            hold_seconds: row.get("hold_seconds"),
            cargo_multiplier_milli: row.get("applied_cargo_multiplier_milli"),
            cargo_metal: row.get("cargo_metal"),
            cargo_crystal: row.get("cargo_crystal"),
            cargo_deuterium: row.get("cargo_deuterium"),
            holds_until_unix: row.get("holds_until_unix"),
            generation: row.get("phase_generation"),
            claim_attempt: row.get("claim_attempt"),
            resolution_seed,
            ships: ships
                .iter()
                .filter(|ship| ship.get::<_, i32>("fleet_id") == id)
                .map(|ship| (ship.get("ship_type"), ship.get("current_count")))
                .collect(),
            new_cargo: OnceLock::new(),
        });
    }
    missions.sort_by_key(|mission| fleet_ids.iter().position(|id| *id == mission.id));
    Ok(missions)
}

/// Of these players, those whose account may not take part in a battle now: in
/// vacation, banned, suspended or closed (ACS-009). The caller holds their rows.
pub(crate) async fn restricted_players(
    transaction: &Transaction<'_>,
    user_ids: &[i32],
) -> DbResult<BTreeSet<i32>> {
    transaction
        .query(
            "SELECT id FROM users
             WHERE id = ANY($1) AND (
                 vacation_mode OR is_banned OR privacy_restriction_active
                 OR privacy_erasure_pending OR COALESCE(is_locked, FALSE)
                 OR COALESCE(account_status, 'active') <> 'active'
                 OR EXISTS (SELECT 1 FROM account_suspensions AS suspension
                            WHERE suspension.user_id = users.id AND suspension.is_active
                              AND suspension.lifted_at IS NULL
                              AND (suspension.expires_at IS NULL
                                   OR suspension.expires_at > now())))",
            &[&user_ids],
        )
        .await
        .map(|rows| rows.iter().map(|row| row.get("id")).collect())
        .map_err(db_error_text)
}

/// The battle of a group is fought or called off. Done before its fleets change,
/// so that open windows hear of it once.
pub(crate) async fn complete_group(transaction: &Transaction<'_>, group_id: i32) -> DbResult<()> {
    transaction
        .execute(
            "UPDATE acs_groups SET status = 'completed' WHERE id = $1 AND status = 'forming'",
            &[&group_id],
        )
        .await
        .map_err(db_error_text)?;
    withdraw_open_invitations(transaction, &[group_id]).await
}

async fn withdraw_open_invitations(
    transaction: &Transaction<'_>,
    group_ids: &[i32],
) -> DbResult<()> {
    transaction
        .execute(
            "UPDATE acs_invitations SET status = 'withdrawn', answered_at = clock_timestamp()
             WHERE group_id = ANY($1) AND status = 'open'",
            &[&group_ids],
        )
        .await
        .map(|_| ())
        .map_err(db_error_text)
}

/// Groups whose last fleet has turned round. A group without a fleet on its way
/// never gets one again, so this needs no lock order.
pub(crate) async fn cancel_empty_groups(transaction: &Transaction<'_>) -> DbResult<()> {
    let groups = transaction
        .query(
            "UPDATE acs_groups SET status = 'cancelled'
             WHERE id IN (
                 SELECT acs.id FROM acs_groups AS acs
                 WHERE acs.status = 'forming'
                   AND NOT EXISTS (SELECT 1 FROM fleets
                                   WHERE acs_group_id = acs.id AND status = 'outbound')
                 ORDER BY acs.id LIMIT 100 FOR UPDATE SKIP LOCKED)
             RETURNING id",
            &[],
        )
        .await
        .map_err(db_error_text)?
        .iter()
        .map(|row| row.get("id"))
        .collect::<Vec<_>>();
    if groups.is_empty() {
        return Ok(());
    }
    // Only here is it certain that no other fleet of the group still comes.
    let attacks = transaction
        .query(
            "SELECT MIN(id) AS id FROM fleets WHERE acs_group_id = ANY($1) GROUP BY acs_group_id",
            &[&groups],
        )
        .await
        .map_err(db_error_text)?;
    for attack in &attacks {
        tell_attack_is_over(transaction, attack.get("id")).await?;
    }
    withdraw_open_invitations(transaction, &groups).await
}

/// Whether the fleet belongs to a joint attack, whose end [`cancel_empty_groups`]
/// reports to the target.
pub(crate) async fn in_group(transaction: &Transaction<'_>, fleet_id: i32) -> DbResult<bool> {
    transaction
        .query_one(
            "SELECT acs_group_id IS NOT NULL FROM fleets WHERE id = $1",
            &[&fleet_id],
        )
        .await
        .map(|row| row.get(0))
        .map_err(db_error_text)
}

pub(crate) fn group_id_from(value: &str) -> Result<i32, FleetWriteError> {
    parse_i32(value).map_err(|_| FleetWriteError::NotFound)
}
