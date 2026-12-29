//! Rolling attack budget, applied to previews and dispatches under the same
//! account locks as inventory checks. Launch facts survive losses and recalls.

use game_fleet::FleetMissionType;
use serde_json::{json, Value};

use super::launch::AccountState;
use super::types::{map_fleet_db_error, FleetLaunchInput, FleetWriteError, LocationState};
use crate::cached::{Cached, Transaction};

/// Return a review marker only for a launch that would otherwise be blocked.
/// The caller stores it as part of the one committed fleet dispatch.
pub(super) async fn check(
    transaction: &Transaction<'_>,
    account: &AccountState,
    input: &FleetLaunchInput,
    mission: FleetMissionType,
    target: Option<&LocationState>,
) -> Result<Option<Value>, FleetWriteError> {
    let Some(target) = target else {
        return Ok(None);
    };
    match mission {
        FleetMissionType::Attack
        | FleetMissionType::AcsAttack
        | FleetMissionType::AcsJoin
        | FleetMissionType::Destroy => {}
        FleetMissionType::Espionage if input.ships.keys().any(|key| key != "espionage_probe") => {}
        _ => return Ok(None),
    }

    // Only the launch history is counted. Converting a solo attack to the
    // leader of a joint attack never spends a second slot. Exemptions apply
    // at dispatch, and do not erase the history if the exemption ends.
    let row = transaction.query_opt(
        "WITH policy AS MATERIALIZED (
            SELECT jsonb_object_agg(c.parameter_key, COALESCE(u.game_settings->>c.parameter_key,
                    c.current_value)) AS rules
            FROM universes u CROSS JOIN config_parameters c
            WHERE u.id=$1 AND c.parameter_key LIKE 'fair!_play.bash!_%' ESCAPE '!'
              AND c.retired_at IS NULL
         ), limits AS MATERIALIZED (
            SELECT (rules->>'fair_play.bash_limit')::integer AS cap,
                   (rules->>'fair_play.bash_window_hours')::integer AS hours,
                   (rules->>'fair_play.bash_per_player')::boolean AS combined,
                   (rules->>'fair_play.bash_count_recalls')::boolean AS recalls,
                   (rules->>'fair_play.bash_count_defender_wins')::boolean AS defeats,
                   (rules->>'fair_play.bash_observe_only')::boolean AS observe
            FROM policy, users a, users d
            WHERE (rules->>'fair_play.bash_enabled')::boolean
              AND a.id=$2 AND d.id=$3 AND a.universe_id=$1 AND d.universe_id=$1
              AND NOT fair_play_exempt(a.id,$1,'bash')
              AND NOT ((rules->>'fair_play.bash_exempt_bots')::boolean AND d.is_bot)
              AND NOT ((rules->>'fair_play.bash_exempt_wars')::boolean AND EXISTS (
                  SELECT 1 FROM alliance_wars w WHERE w.status <> 'ended'
                   AND w.started_at <= statement_timestamp() AND w.ends_at > statement_timestamp()
                   AND ((w.attacker_alliance_id=a.alliance_id AND w.defender_alliance_id=d.alliance_id)
                     OR (w.defender_alliance_id=a.alliance_id AND w.attacker_alliance_id=d.alliance_id))))
              AND NOT ((rules->>'fair_play.bash_exempt_inactive')::boolean
                  AND greatest(d.created_at, d.last_login, d.last_login_at,
                       (SELECT max(greatest(s.last_interaction_at,s.created_at))
                        FROM auth_sessions s WHERE s.user_id=d.id))
                       <= statement_timestamp() - (rules->>'fair_play.bash_inactive_days')::integer * interval '24 hours')
         )
         SELECT cap,hours,combined,observe FROM limits
         WHERE EXISTS (
            SELECT 1 FROM fleets f
            WHERE f.universe_id=$1 AND f.user_id=$2 AND f.target_owner_id=$3
              AND f.mission_type IN ('attack','acs_attack','acs_join','destroy','espionage')
              AND f.departed_at > statement_timestamp() - hours * interval '1 hour'
              AND (combined OR (f.target_planet_id=$4 AND f.target_moon_id IS NOT DISTINCT FROM $5))
              AND (f.mission_type <> 'espionage' OR f.ships::jsonb - 'espionage_probe' <> '{}'::jsonb)
              AND (recalls OR f.recalled_at IS NULL)
              AND (defeats OR f.result->>'winner' IS DISTINCT FROM 'defender')
            OFFSET (cap - 1) LIMIT 1
         )",
        &[&account.universe_id, &account.user_id, &target.owner_id, &target.planet_id, &target.moon_id],
    ).await.map_err(map_fleet_db_error)?;
    let Some(row) = row else {
        return Ok(None);
    };
    if !row.get::<_, bool>("observe") {
        return Err(FleetWriteError::Invalid(
            "repeated attack limit reached".to_string(),
        ));
    }
    Ok(Some(json!({
        "limit":row.get::<_,i32>("cap"),
        "windowHours":row.get::<_,i32>("hours"),
        "perPlayer":row.get::<_,bool>("combined")
    })))
}
