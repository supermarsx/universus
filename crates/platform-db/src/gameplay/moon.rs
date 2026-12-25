//! What an order on a moon depends on.
//!
//! A moon has no mines, stores or energy. Its fields come from the lunar base
//! alone, and only its own robotics and nanite factories make it faster.

use std::collections::BTreeMap;
use std::fmt;

use game_economy::{Building, Location};
use game_moon::mechanics::{moon_fields, MoonRules};

use crate::cached::{Cached, Transaction};
use crate::config::load_balance_for_user;

use super::buildings::open_building_levels;
use super::effects::load_work_speeds;
use super::research::{map_research_row, research_select_sql};
use super::settings::GameplayOrderContext;
use super::settle::{read_materialization_error, ON_VACATION};
use super::site::Site;
use super::types::{map_write_db_error, parse_optional_id, GameplayPlanetRow, GameplayWriteError};
use crate::{read_moons, Database, DbResult, MoonFilter, MoonRow};

/// Everything that decides price, time and admissibility of an order on one
/// moon.
#[derive(Debug, Clone, PartialEq)]
pub struct MoonOrderContext {
    pub moon: MoonRow,
    pub rules: MoonRules,
    /// The moon in the form that prices and times are worked out from. Only its
    /// stock, buildings, units and coordinates mean anything.
    pub orders: GameplayOrderContext,
}

/// Why a building cannot be ordered on a moon, whatever it costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoonBuildingRefusal {
    OnVacation,
    NeedsLunarBase,
    /// The lunar base stands, or is ordered, up to its highest level.
    LunarBaseComplete {
        max: i32,
    },
    NoFreeField {
        total: i32,
    },
}

impl MoonBuildingRefusal {
    /// Names the reason to programs. It never changes.
    pub fn code(self) -> &'static str {
        match self {
            Self::OnVacation => "on_vacation",
            Self::NeedsLunarBase => "needs_lunar_base",
            Self::LunarBaseComplete { .. } => "lunar_base_complete",
            Self::NoFreeField { .. } => "no_free_field",
        }
    }
}

impl fmt::Display for MoonBuildingRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OnVacation => formatter.write_str(ON_VACATION),
            Self::NeedsLunarBase => formatter.write_str("This moon needs a lunar base first"),
            Self::LunarBaseComplete { max } => {
                write!(formatter, "A lunar base has at most level {max}")
            }
            Self::NoFreeField { total } => write!(
                formatter,
                "All {total} building fields of this moon are in use"
            ),
        }
    }
}

impl MoonOrderContext {
    /// Why no order can be given for `building`, whatever it costs.
    pub fn building_refusal(&self, building: Building) -> Option<MoonBuildingRefusal> {
        if self.orders.on_vacation {
            return Some(MoonBuildingRefusal::OnVacation);
        }
        moon_building_refusal(
            building.key(),
            &self.moon.buildings,
            &self.orders.open_buildings,
            &self.rules,
        )
    }
}

/// Buildings that can stand on a moon, in catalogue order.
pub fn moon_buildings() -> impl Iterator<Item = Building> {
    Building::ALL
        .iter()
        .copied()
        .filter(|building| building.allowed_on(Location::Moon))
}

/// Why one more level of `building` cannot be ordered (MOO-009, MOO-010).
///
/// `open` holds the levels in the building queue. They take fields, but a lunar
/// base gives its own only when it stands.
pub(crate) fn moon_building_refusal(
    building: &str,
    levels: &BTreeMap<String, i32>,
    open: &BTreeMap<String, i32>,
    rules: &MoonRules,
) -> Option<MoonBuildingRefusal> {
    let lunar_base = Building::LunarBase.key();
    let of = |counts: &BTreeMap<String, i32>| counts.get(lunar_base).copied().unwrap_or(0);
    let built = of(levels);
    if building != lunar_base && built < 1 {
        return Some(MoonBuildingRefusal::NeedsLunarBase);
    }
    if building == lunar_base && built.saturating_add(of(open)) >= rules.max_lunar_base {
        return Some(MoonBuildingRefusal::LunarBaseComplete {
            max: rules.max_lunar_base,
        });
    }
    let used = levels
        .values()
        .chain(open.values())
        .fold(0_i32, |sum, levels| sum.saturating_add(*levels));
    let fields = moon_fields(built, used, rules);
    (fields.free() == 0).then_some(MoonBuildingRefusal::NoFreeField {
        total: fields.total,
    })
}

/// The universe and the levels of all buildings on a moon.
pub(crate) async fn moon_building_levels(
    transaction: &Transaction<'_>,
    moon_id: i32,
) -> Result<(i64, BTreeMap<String, i32>), GameplayWriteError> {
    let columns = moon_buildings()
        .filter_map(|building| building.column(Location::Moon))
        .map(|column| format!("COALESCE({column}, 0) AS {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    let row = transaction
        .query_one(
            &format!("SELECT universe_id, {columns} FROM moons WHERE id = $1"),
            &[&moon_id],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok((
        row.get("universe_id"),
        moon_buildings()
            .filter_map(|building| {
                let column = building.column(Location::Moon)?;
                Some((building.key().to_string(), row.get(column)))
            })
            .collect(),
    ))
}

impl Database {
    /// `None` if the player has no such moon.
    pub async fn moon_order_context(
        &self,
        user_id: &str,
        moon_id: &str,
    ) -> DbResult<Option<MoonOrderContext>> {
        let (Some(user_id), Some(moon_id)) =
            (parse_optional_id(user_id), parse_optional_id(moon_id))
        else {
            return Ok(None);
        };
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        read_context(&transaction, user_id, moon_id)
            .await
            .map_err(read_materialization_error)
    }
}

pub(super) async fn read_context(
    transaction: &Transaction<'_>,
    user_id: i32,
    moon_id: i32,
) -> Result<Option<MoonOrderContext>, GameplayWriteError> {
    let settings = load_balance_for_user(&**transaction, user_id)
        .await
        .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
    let Some(moon) = read_moons(
        &**transaction,
        user_id,
        MoonFilter::Moon(moon_id),
        &settings.moon,
    )
    .await
    .map_err(map_write_db_error)?
    .pop() else {
        return Ok(None);
    };
    let research = transaction
        .query_opt(&research_select_sql(), &[&user_id])
        .await
        .map_err(map_write_db_error)?
        .map(|row| map_research_row(&row))
        .ok_or_else(|| {
            GameplayWriteError::Database("the player has no research record".to_string())
        })?;
    let row = transaction
        .query_one(
            "SELECT universe.speed, player.vacation_mode
             FROM users AS player
             JOIN universes AS universe ON universe.id = $2
             WHERE player.id = $1",
            &[&user_id, &moon.universe_id],
        )
        .await
        .map_err(map_write_db_error)?;
    let orders = GameplayOrderContext {
        planet: priced_as_planet(&moon),
        research,
        universe_speed: row.get("speed"),
        speeds: load_work_speeds(transaction, user_id).await?,
        open_buildings: open_building_levels(transaction, Site::Moon(moon_id)).await?,
        other_laboratories: Vec::new(),
        on_vacation: row.get("vacation_mode"),
        economy: settings.economy,
    };
    Ok(Some(MoonOrderContext {
        moon,
        rules: settings.moon,
        orders,
    }))
}

fn priced_as_planet(moon: &MoonRow) -> GameplayPlanetRow {
    GameplayPlanetRow {
        id: moon.planet_id.to_string(),
        user_id: moon.user_id.to_string(),
        universe_id: moon.universe_id,
        name: moon.name.clone(),
        galaxy: moon.galaxy,
        system: moon.system,
        position: moon.position,
        temperature: 0,
        temperature_min: 0,
        fields_base: moon.fields.total,
        diameter: moon.diameter,
        planet_type: String::new(),
        visual_archetype: String::new(),
        visual_seed: 0,
        metal: moon.metal,
        crystal: moon.crystal,
        deuterium: moon.deuterium,
        energy: 0,
        buildings: moon.buildings.clone(),
        ships: moon.ships.clone(),
        defences: moon.defences.clone(),
        missiles: BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(entries: &[(&str, i32)]) -> BTreeMap<String, i32> {
        entries
            .iter()
            .map(|(key, level)| (key.to_string(), *level))
            .collect()
    }

    fn refusal(
        building: &str,
        built: &[(&str, i32)],
        open: &[(&str, i32)],
    ) -> Option<MoonBuildingRefusal> {
        moon_building_refusal(
            building,
            &levels(built),
            &levels(open),
            &MoonRules::default(),
        )
    }

    #[test]
    fn moo_010_a_bare_moon_takes_only_a_lunar_base() {
        assert_eq!(refusal("lunar_base", &[], &[]), None);
        for building in moon_buildings().filter(|building| *building != Building::LunarBase) {
            assert!(
                refusal(building.key(), &[], &[]).is_some(),
                "{building} on a bare moon"
            );
        }
        // Ordered is not built.
        assert!(refusal("robotics_factory", &[], &[("lunar_base", 1)]).is_some());
    }

    #[test]
    fn moo_009_every_level_takes_a_field_and_a_full_moon_refuses() {
        let base = ("lunar_base", 1);
        assert_eq!(refusal("robotics_factory", &[base], &[]), None);
        let two = [base, ("robotics_factory", 2)];
        assert_eq!(refusal("shipyard", &two, &[]), None);
        assert!(refusal("shipyard", &two, &[("shipyard", 1)]).is_some());
        let full = [base, ("robotics_factory", 3)];
        assert!(refusal("shipyard", &full, &[]).is_some());
        assert!(refusal("lunar_base", &full, &[]).is_some());
    }

    #[test]
    fn a_refusal_names_its_reason_and_the_limit() {
        use MoonBuildingRefusal::{LunarBaseComplete, NeedsLunarBase, NoFreeField, OnVacation};
        assert_eq!(refusal("shipyard", &[], &[]), Some(NeedsLunarBase));
        assert_eq!(
            refusal("lunar_base", &[("lunar_base", 10)], &[]),
            Some(LunarBaseComplete { max: 10 })
        );
        let full = [("lunar_base", 1), ("robotics_factory", 3)];
        assert_eq!(
            refusal("shipyard", &full, &[]),
            Some(NoFreeField { total: 4 })
        );
        let codes = [
            OnVacation,
            NeedsLunarBase,
            LunarBaseComplete { max: 10 },
            NoFreeField { total: 4 },
        ]
        .map(MoonBuildingRefusal::code);
        assert_eq!(
            codes,
            [
                "on_vacation",
                "needs_lunar_base",
                "lunar_base_complete",
                "no_free_field"
            ]
        );
    }

    #[test]
    fn moo_009_the_lunar_base_ends_at_level_ten() {
        assert_eq!(refusal("lunar_base", &[("lunar_base", 9)], &[]), None);
        assert!(refusal("lunar_base", &[("lunar_base", 9)], &[("lunar_base", 1)]).is_some());
        assert!(refusal("lunar_base", &[("lunar_base", 10)], &[]).is_some());
    }
}
