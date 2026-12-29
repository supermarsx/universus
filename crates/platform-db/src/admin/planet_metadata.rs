//! Planet corrections use the ordinary staff action and settlement paths.
//! The caller supplies the version of the editable fields they inspected,
//! not a timestamp that changes with every stock settlement.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{tell_player, Done, Work};
use crate::gameplay::settle::{lock_planet, map_planet_row, planet_select_sql, MAX_PLANET_NAME};
use crate::{StaffError, FIELDS_PER_TERRAFORMER};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StaffPlanetMetadata {
    pub name: String,
    pub diameter: i32,
    pub fields_base: i32,
    pub temperature_min: i32,
    /// Maximum temperature used for satellite output and deuterium production.
    pub temperature: i32,
    pub planet_type: String,
}

impl StaffPlanetMetadata {
    fn validate(&self) -> Result<&'static str, StaffError> {
        if !(1..=MAX_PLANET_NAME).contains(&self.name.chars().count())
            || self.name.chars().any(char::is_control)
            || game_messaging::check_player_text(&self.name).is_err()
        {
            return Err(StaffError::Invalid("name"));
        }
        if !(1_000..=200_000).contains(&self.diameter) {
            return Err(StaffError::Invalid("diameter"));
        }
        if !(1..=1_000).contains(&self.fields_base) {
            return Err(StaffError::Invalid("fields_base"));
        }
        if self.temperature_min < -273
            || self.temperature > 500
            || self.temperature_min > self.temperature
        {
            return Err(StaffError::Invalid("temperature"));
        }
        // A representative renderer archetype of each family in migration 124.
        // Never allow a moon or an arbitrary client-provided picture identifier.
        Ok(match self.planet_type.as_str() {
            "rocky" => "mercury-like",
            "lava" => "lava-magma",
            "sulfur" => "sulfur-io-like",
            "clouded" => "venus-like",
            "desert" => "desert-dune",
            "carbon" => "carbon",
            "temperate" => "earth-like",
            "eyeball" => "tidally-locked-eyeball",
            "city" => "ecumenopolis",
            "ocean" => "global-ocean",
            "ice" => "cryogenic-ice",
            "exotic" => "hydrocarbon-titan-like",
            "ice-giant" => "blue-ice-giant",
            "gas-giant" => "banded-gas-giant",
            _ => return Err(StaffError::Invalid("planet_type")),
        })
    }

    fn snapshot(&self, planet_id: i32, archetype: &str) -> Value {
        let mut row = json!(self);
        row["planetId"] = json!(planet_id);
        row["visualArchetype"] = json!(archetype);
        row
    }
}

// Check each stage, not just the end of the queue. A terraformer demolition
// frees one field but removes all the fields its level provided.
fn fits(mut used: i32, mut total: i32, orders: impl Iterator<Item = (bool, bool)>) -> bool {
    if used > total {
        return false;
    }
    for (terraformer, demolition) in orders {
        let delta = if demolition { -1 } else { 1 };
        used += delta;
        if terraformer {
            total += delta * FIELDS_PER_TERRAFORMER;
        }
        if used > total {
            return false;
        }
    }
    true
}

pub(super) async fn apply(
    work: &Work<'_>,
    user: i32,
    planet: i32,
    expected: &StaffPlanetMetadata,
    proposed: &StaffPlanetMetadata,
) -> Result<Done, StaffError> {
    let tx = work.transaction;
    let mut next = proposed.clone();
    next.name = next.name.trim().to_owned();
    let default_art = next.validate()?;
    tx.query_opt(
        "SELECT id FROM users WHERE id=$1 FOR NO KEY UPDATE",
        &[&user],
    )
    .await?
    .ok_or(StaffError::NotFound)?;
    // Settle all past production under the previous temperature. This locks
    // the site and rechecks ownership even if it changed after authorization.
    lock_planet(tx, user, planet, None).await?;
    let row = tx
        .query_one(
            &format!("{} WHERE id=$1 AND user_id=$2", planet_select_sql()),
            &[&planet, &user],
        )
        .await?;
    let mut state = map_planet_row(&row);
    let current = StaffPlanetMetadata {
        name: state.name.clone(),
        diameter: state.diameter,
        fields_base: state.fields_base,
        temperature_min: state.temperature_min,
        temperature: state.temperature,
        planet_type: state.planet_type.clone(),
    };
    if &current != expected {
        return Err(StaffError::Conflict("state_changed"));
    }
    if current == next {
        return Err(StaffError::Conflict("no_change"));
    }
    if next.fields_base < current.fields_base {
        state.fields_base = next.fields_base;
        let orders=tx.query(
            "SELECT building_type='terraformer',is_demolition FROM construction_queue
             WHERE planet_id=$1 AND location_type='planet' AND status IN ('queued','processing','waiting')
             ORDER BY status='waiting',ordered_at NULLS FIRST,id FOR UPDATE",
            &[&planet],
        ).await?;
        if !fits(
            state.used_fields(),
            state.total_fields(),
            orders.iter().map(|r| (r.get(0), r.get(1))),
        ) {
            return Err(StaffError::Conflict("no_free_field"));
        }
    }
    let archetype = if next.planet_type == current.planet_type {
        state.visual_archetype.clone()
    } else {
        format!("catalog.archetype.{default_art}")
    };
    tx.execute(
        "UPDATE planets SET name=$3, diameter=$4, fields_base=$5, temperature_min=$6,
                temperature=$7, planet_type=$8, visual_archetype=$9
         WHERE id=$1 AND user_id=$2",
        &[
            &planet,
            &user,
            &next.name,
            &next.diameter,
            &next.fields_base,
            &next.temperature_min,
            &next.temperature,
            &next.planet_type,
            &archetype,
        ],
    )
    .await?;
    if current.temperature != next.temperature {
        // Recompute stored energy immediately at the same transaction time.
        lock_planet(tx, user, planet, None).await?;
    }
    tx.execute(
        "INSERT INTO live_events (user_id,event_type,payload)
         VALUES ($1,'production.changed',jsonb_build_object('planetId',$2::INTEGER))",
        &[&user, &planet],
    )
    .await?;
    tell_player(
        tx,
        user,
        "planet_adjusted",
        json!({"planetId":planet,"name":next.name,"reason":work.reason}),
    )
    .await?;
    Ok(Done::new(
        current.snapshot(planet, &state.visual_archetype),
        next.snapshot(planet, &archetype),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StaffChange, Worth};
    use platform_auth::Permission;

    fn talos() -> StaffPlanetMetadata {
        StaffPlanetMetadata {
            name: "Talos".into(),
            diameter: 12_800,
            fields_base: 163,
            temperature_min: -20,
            temperature: 20,
            planet_type: "temperate".into(),
        }
    }

    #[test]
    fn protected_player_change_and_strict_editor_contract() {
        let next = StaffPlanetMetadata {
            planet_type: "ice-giant".into(),
            ..talos()
        };
        let mut payload = json!(next);
        assert_eq!(payload["fieldsBase"], 163);
        assert_eq!(payload["temperatureMin"], -20);
        assert_eq!(payload["planetType"], "ice-giant");
        assert_eq!(next.validate().unwrap(), "blue-ice-giant");
        payload["visualSeed"] = json!(12);
        assert!(serde_json::from_value::<StaffPlanetMetadata>(payload).is_err());
        let change = StaffChange::SetPlanet {
            user_id: 2,
            planet_id: 4,
            expected: talos(),
            metadata: next,
        };
        assert_eq!(change.permission(), Permission::GameResources);
        assert!(change.is_destructive());
        assert!(change.is_player_edit());
        assert_eq!(change.worth(), Worth::Player);
        assert_eq!(change.name(), "player.planet");
    }

    #[test]
    fn reject_invalid_planet_data_and_non_planet_art() {
        for (field, value) in [
            ("name", json!("")),
            ("name", json!("x".repeat(33))),
            ("name", json!("a\nb")),
            ("name", json!("https://example.com")),
            ("fieldsBase", json!(0)),
            ("fieldsBase", json!(1001)),
            ("temperatureMin", json!(-274)),
            ("temperatureMin", json!(21)),
            ("temperature", json!(501)),
            ("diameter", json!(999)),
            ("diameter", json!(200_001)),
            ("planetType", json!("moon")),
            ("planetType", json!("catalog.archetype.earth-like")),
        ] {
            let mut raw = json!(talos());
            raw[field] = value;
            assert!(
                serde_json::from_value::<StaffPlanetMetadata>(raw)
                    .unwrap()
                    .validate()
                    .is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn reduced_capacity_must_cover_the_current_and_intermediate_states() {
        let build = (false, false);
        let terraformer = (true, false);
        let dismantle = (true, true);
        assert!(!fits(8, 7, [terraformer].into_iter()));
        assert!(!fits(7, 8, [build, build, terraformer].into_iter()));
        assert!(fits(8, 8, [terraformer, build].into_iter()));
        assert!(!fits(7, 10, [dismantle].into_iter()));
        assert!(fits(6, 10, [dismantle].into_iter()));
    }
}
