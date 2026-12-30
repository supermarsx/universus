//! What missing energy costs a planet, what the next level of a building
//! changes, and the ways out of a shortage (ECO-013 to ECO-017).
//!
//! Everything is worked out by the calculation that credits the stock, from the
//! state it has just settled and with one level changed.

use game_economy::{Building, Cost, Unit};

use super::quotes::{building_quote, level_price, unit_quote};
use super::settle::{
    calculate_resource_materialization, finish_read, finite_floor_to_i64, materialize_planet,
    read_materialization_error, ResourceAccrualSnapshot, ResourceMaterialization,
};
use super::types::{parse_optional_id, ExactResources, GameplayWriteError};
use super::GameplayOrderContext;
use crate::{Database, DbResult};

/// Levels above the next order that are looked at for a way out.
const LEVELS_AHEAD: i32 = 10;
/// More satellites than this are no advice.
const MOST_SATELLITES: i64 = 100_000;

/// The buildings that change what a planet makes in an hour.
const PRODUCERS: [Building; 5] = [
    Building::MetalMine,
    Building::CrystalMine,
    Building::DeuteriumSynthesizer,
    Building::SolarPlant,
    Building::FusionReactor,
];

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnergyOutlook {
    pub net: i64,
    pub production_factor: f64,
    pub mines: Vec<MineOutput>,
    pub next_levels: Vec<NextLevel>,
    /// Both scenarios use the same production sliders, fuel and active bonuses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_queue: Option<QueueOutlook>,
    /// Empty while there is enough energy.
    pub ways: Vec<EnergyWay>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueOutlook {
    pub net: i64,
    pub production_factor: f64,
    pub mines: Vec<MineOutput>,
    pub next_levels: Vec<NextLevel>,
    pub without_queue: Vec<NextLevel>,
}

/// One mine as it works now, and as it would with enough energy. Without the
/// base income, which needs no mine.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MineOutput {
    pub building: String,
    pub per_hour: f64,
    pub full_per_hour: f64,
    /// Includes the mine's share of Excavator power at its selected operating rate.
    pub energy: i64,
}

/// The planet after the next order for a building.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NextLevel {
    pub building: String,
    pub level: i32,
    pub net: i64,
    pub production_factor: f64,
    /// What this mine makes more in an hour, and what it would with enough
    /// energy. `None` for a power plant.
    pub gain: Option<f64>,
    pub full_gain: Option<f64>,
    /// All mines together make less than now.
    pub output_falls: bool,
}

/// One order, or some levels one after the other, that ends the shortage.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnergyWay {
    pub item: String,
    /// The level to reach, or how many satellites to add.
    pub level: Option<i32>,
    pub count: Option<i64>,
    /// The levels are in the queue already.
    pub ordered: bool,
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub seconds: i64,
}

fn at(snapshot: ResourceAccrualSnapshot) -> Result<ResourceMaterialization, String> {
    calculate_resource_materialization(snapshot)
}

fn is_covered(planet: &ResourceMaterialization) -> bool {
    planet.energy_supply >= planet.energy_demand
}

/// What the mines make in an hour, each alone.
fn output(planet: &ResourceMaterialization) -> [f64; 3] {
    let ExactResources {
        metal,
        crystal,
        deuterium,
    } = planet.full_per_hour;
    [metal, crystal, deuterium].map(|full| full * planet.production_factor)
}

fn mines(planet: &ResourceMaterialization) -> Result<Vec<MineOutput>, String> {
    let snapshot = planet.settled;
    let full = planet.full_per_hour;
    let [metal, crystal, deuterium] = snapshot.mine_demand();
    [
        (Building::MetalMine, snapshot.metal_mine, full.metal, metal),
        (
            Building::CrystalMine,
            snapshot.crystal_mine,
            full.crystal,
            crystal,
        ),
        (
            Building::DeuteriumSynthesizer,
            snapshot.deuterium_synthesizer,
            full.deuterium,
            deuterium,
        ),
    ]
    .into_iter()
    .filter(|(_, level, _, _)| *level > 0)
    .map(|(building, _, full_per_hour, energy)| {
        Ok(MineOutput {
            building: building.key().to_string(),
            per_hour: full_per_hour * planet.production_factor,
            full_per_hour,
            energy: finite_floor_to_i64(energy)?,
        })
    })
    .collect()
}

fn next_level(
    now: &ResourceMaterialization,
    building: Building,
    level: i32,
) -> Result<NextLevel, String> {
    let after = at(now.settled.with_level(building, level))?;
    let (made, will_make) = (output(now), output(&after));
    let own = match building {
        Building::MetalMine => Some((0, after.full_per_hour.metal - now.full_per_hour.metal)),
        Building::CrystalMine => Some((1, after.full_per_hour.crystal - now.full_per_hour.crystal)),
        Building::DeuteriumSynthesizer => Some((
            2,
            after.full_per_hour.deuterium - now.full_per_hour.deuterium,
        )),
        _ => None,
    };
    let sum = |amounts: [f64; 3]| amounts.iter().sum::<f64>();
    Ok(NextLevel {
        building: building.key().to_string(),
        level,
        net: finite_floor_to_i64(after.energy_supply - after.energy_demand)?,
        production_factor: after.production_factor,
        gain: own.map(|(index, _)| will_make[index] - made[index]),
        full_gain: own.map(|(_, gain)| gain),
        output_falls: sum(will_make) < sum(made) - 1e-6,
    })
}

/// The first level above `present` that covers what the mines ask for. A reactor
/// that would burn the stock empty helps only for a while and does not count.
fn covering_level(
    now: &ResourceMaterialization,
    building: Building,
    present: i32,
    last: i32,
) -> Result<Option<i32>, String> {
    for level in present.saturating_add(1)..=last {
        let after = at(now.settled.with_level(building, level))?;
        if is_covered(&after) && after.drained_per_hour.is_none() {
            return Ok(Some(level));
        }
    }
    Ok(None)
}

fn covering_satellites(now: &ResourceMaterialization) -> Result<Option<i64>, String> {
    let covers = |more: i64| {
        let mut snapshot = now.settled;
        snapshot.solar_satellites = snapshot.solar_satellites.saturating_add(more);
        at(snapshot).map(|after| is_covered(&after) && after.drained_per_hour.is_none())
    };
    // On a very cold planet a satellite gives nothing.
    if !covers(MOST_SATELLITES)? {
        return Ok(None);
    }
    let (mut too_few, mut enough) = (0, MOST_SATELLITES);
    while enough - too_few > 1 {
        let middle = (too_few + enough) / 2;
        if covers(middle)? {
            enough = middle;
        } else {
            too_few = middle;
        }
    }
    Ok(Some(enough))
}

fn building_way(
    user_id: &str,
    context: &GameplayOrderContext,
    now: &ResourceMaterialization,
    building: Building,
) -> Result<Option<EnergyWay>, String> {
    let present = context.building_level(building);
    let Some(next) = context.next_building_level(building) else {
        return Ok(None);
    };
    let Some(level) = covering_level(now, building, present, next.saturating_add(LEVELS_AHEAD))?
    else {
        return Ok(None);
    };
    let mut way = EnergyWay {
        item: building.key().to_string(),
        level: Some(level),
        count: None,
        ordered: level < next,
        metal: 0,
        crystal: 0,
        deuterium: 0,
        seconds: 0,
    };
    if way.ordered {
        return Ok(Some(way));
    }
    let queued = context.open_buildings.values().sum::<i32>();
    let free = context.planet.total_fields() - context.planet.used_fields() - queued;
    if building_quote(user_id, context, building).is_err() || level - next >= free {
        return Ok(None);
    }
    for step in next..=level {
        let Ok((cost, seconds)) = level_price(context, building, step) else {
            return Ok(None);
        };
        let Cost {
            metal,
            crystal,
            deuterium,
            ..
        } = cost;
        way.metal = way.metal.saturating_add(metal);
        way.crystal = way.crystal.saturating_add(crystal);
        way.deuterium = way.deuterium.saturating_add(deuterium);
        way.seconds = way.seconds.saturating_add(seconds);
    }
    Ok(Some(way))
}

fn satellite_way(
    user_id: &str,
    context: &GameplayOrderContext,
    now: &ResourceMaterialization,
) -> Result<Option<EnergyWay>, String> {
    let Some(count) = covering_satellites(now)? else {
        return Ok(None);
    };
    // Without a shipyard, or with more than one order may have, it is no way.
    let quote = unit_quote(user_id, context, Unit::SolarSatellite, count);
    Ok(quote.ok().map(|quote| EnergyWay {
        item: Unit::SolarSatellite.key().to_string(),
        level: None,
        count: Some(count),
        ordered: false,
        metal: quote.metal_cost,
        crystal: quote.crystal_cost,
        deuterium: quote.deuterium_cost,
        seconds: quote.duration_seconds,
    }))
}

// Waiting orders are conditional on payment. Apply their levels together so
// that additional power, mine demand and Excavator limits interact correctly.
// Times and prices remain the quotes fixed when an order is submitted.
fn queue_outlook(
    now: &ResourceMaterialization,
    levels: [(Building, i32, i32); 5],
) -> Result<Option<QueueOutlook>, String> {
    if levels.iter().all(|(_, current, queued)| current == queued) {
        return Ok(None);
    }
    let snapshot = levels
        .iter()
        .fold(now.settled, |snapshot, &(building, _, level)| {
            snapshot.with_level(building, level)
        });
    let queued = at(snapshot)?;
    let next = |base: &ResourceMaterialization, include_queue: bool| {
        levels
            .iter()
            .filter_map(|&(building, current, planned)| {
                let level = if include_queue { planned } else { current };
                Some(next_level(base, building, level.checked_add(1)?))
            })
            .collect::<Result<Vec<_>, String>>()
    };
    Ok(Some(QueueOutlook {
        net: finite_floor_to_i64(queued.energy_supply - queued.energy_demand)?,
        production_factor: queued.production_factor,
        mines: mines(&queued)?,
        next_levels: next(&queued, true)?,
        without_queue: next(now, false)?,
    }))
}

pub(super) fn energy_outlook(
    user_id: &str,
    context: &GameplayOrderContext,
    now: &ResourceMaterialization,
) -> Result<EnergyOutlook, String> {
    let next_levels = PRODUCERS
        .into_iter()
        .filter_map(|building| Some((building, context.next_building_level(building)?)))
        .map(|(building, level)| next_level(now, building, level))
        .collect::<Result<_, _>>()?;
    let ways = if is_covered(now) {
        Vec::new()
    } else {
        [
            building_way(user_id, context, now, Building::SolarPlant)?,
            satellite_way(user_id, context, now)?,
            building_way(user_id, context, now, Building::FusionReactor)?,
        ]
        .into_iter()
        .flatten()
        .collect()
    };
    Ok(EnergyOutlook {
        net: finite_floor_to_i64(now.energy_supply - now.energy_demand)?,
        production_factor: now.production_factor,
        mines: mines(now)?,
        next_levels,
        after_queue: queue_outlook(
            now,
            PRODUCERS.map(|building| {
                let current = context.building_level(building);
                let added = context
                    .open_buildings
                    .get(building.key())
                    .copied()
                    .unwrap_or_default();
                (building, current, current.saturating_add(added))
            }),
        )?,
        ways,
    })
}

impl Database {
    /// `None` for a planet of somebody else. In vacation nothing is made, so
    /// there is nothing to say either: every list is empty.
    pub async fn gameplay_energy_outlook(
        &self,
        user_id: &str,
        context: &GameplayOrderContext,
    ) -> DbResult<Option<EnergyOutlook>> {
        let (Some(owner), Some(planet_id)) = (
            parse_optional_id(user_id),
            parse_optional_id(&context.planet.id),
        ) else {
            return Ok(None);
        };
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        let (planet, now) = match materialize_planet(&transaction, owner, planet_id, None).await {
            Ok(settled) => settled,
            Err(GameplayWriteError::NotFound) => return Ok(None),
            Err(error) => return Err(read_materialization_error(error)),
        };
        finish_read(transaction).await?;
        if planet.on_vacation {
            return Ok(Some(EnergyOutlook {
                net: 0,
                production_factor: 1.0,
                mines: Vec::new(),
                next_levels: Vec::new(),
                after_queue: None,
                ways: Vec::new(),
            }));
        }
        energy_outlook(user_id, context, &now).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::super::settle::tests::accrual_snapshot;
    use super::*;

    /// A planet with the levels of its mines, its solar plant and its reactor.
    fn planet(mines: [i32; 3], solar_plant: i32, reactor: i32) -> ResourceMaterialization {
        let mut snapshot = accrual_snapshot()
            .with_level(Building::MetalMine, mines[0])
            .with_level(Building::CrystalMine, mines[1])
            .with_level(Building::DeuteriumSynthesizer, mines[2])
            .with_level(Building::SolarPlant, solar_plant)
            .with_level(Building::FusionReactor, reactor);
        snapshot.energy_technology = 5;
        at(snapshot).unwrap()
    }

    #[test]
    fn forecast_uses_the_whole_queue_and_keeps_an_isolated_next_level() {
        let now = planet([12, 10, 8], 8, 0);
        let levels = [
            (Building::MetalMine, 12, 14),
            (Building::CrystalMine, 10, 10),
            (Building::DeuteriumSynthesizer, 8, 8),
            (Building::SolarPlant, 8, 11),
            (Building::FusionReactor, 0, 0),
        ];
        let projection = queue_outlook(&now, levels).unwrap().unwrap();
        let planned = planet([14, 10, 8], 11, 0);
        assert_eq!(projection.mines, mines(&planned).unwrap());
        assert_eq!(
            projection.next_levels[0],
            next_level(&planned, Building::MetalMine, 15).unwrap()
        );
        assert_eq!(
            projection.without_queue[0],
            next_level(&now, Building::MetalMine, 13).unwrap()
        );
        assert!(queue_outlook(&now, levels.map(|(b, l, _)| (b, l, l)))
            .unwrap()
            .is_none());
    }

    #[test]
    fn the_smallest_order_that_covers_the_demand_is_found() {
        let now = planet([12, 10, 8], 8, 0);
        assert!(!is_covered(&now));
        let level = covering_level(&now, Building::SolarPlant, 8, 30)
            .unwrap()
            .unwrap();
        assert!(is_covered(&planet([12, 10, 8], level, 0)));
        assert!(!is_covered(&planet([12, 10, 8], level - 1, 0)));
        assert_eq!(
            covering_level(&now, Building::SolarPlant, 8, level - 1).unwrap(),
            None
        );

        let count = covering_satellites(&now).unwrap().unwrap();
        for (more, enough) in [(count - 1, false), (count, true)] {
            let mut snapshot = now.settled;
            snapshot.solar_satellites += more;
            assert_eq!(is_covered(&at(snapshot).unwrap()), enough, "{more}");
        }
        // There a satellite gives nothing.
        let mut cold = now.settled;
        cold.min_temperature = -200;
        cold.max_temperature = -160;
        assert_eq!(covering_satellites(&at(cold).unwrap()).unwrap(), None);
    }

    #[test]
    fn a_reactor_that_burns_the_stock_empty_is_no_way_out() {
        // Without a synthesizer every reactor lives on the stock.
        let now = planet([12, 10, 0], 8, 0);
        assert!(!is_covered(&now));
        assert_eq!(
            covering_level(&now, Building::FusionReactor, 0, 30).unwrap(),
            None
        );
    }

    #[test]
    fn a_mine_too_many_lowers_the_output() {
        let now = planet([20, 20, 20], 12, 0);
        let next = |building, level| next_level(&now, building, level).unwrap();
        let worse = next(Building::DeuteriumSynthesizer, 21);
        assert!(worse.output_falls, "{worse:?}");
        assert!(worse.gain.unwrap() < worse.full_gain.unwrap());
        let better = next(Building::SolarPlant, 13);
        assert!(!better.output_falls);
        assert_eq!(better.gain, None);
        // With energy to spare nothing is lost.
        let now = planet([5, 5, 5], 20, 0);
        let next = next_level(&now, Building::MetalMine, 6).unwrap();
        assert!(next.net >= 0 && !next.output_falls);
        assert!((next.gain.unwrap() - next.full_gain.unwrap()).abs() < 1e-9);
    }
}
