//! Estimate a payment with the ships the bot will actually send. A new sale
//! has no buyer yet, so distinguish likely fuel use from the escrow reserve.

use std::collections::BTreeMap;

use adapter_provider_bot::{trade_carriers, World};
use game_economy::{Technology, Unit};
use game_fleet::movement::{flight_distance, plan_mission, DriveLevels, MissionRequest};
use game_fleet::{
    Coordinates, FleetComposition, FleetMissionType, FleetTargetKind, MovementSettings, Resources,
};
use platform_db::MarketListingRow;

pub(crate) fn estimate(
    world: &mut World,
    listings: &[MarketListingRow],
    settings: Option<MovementSettings>,
) {
    let places: BTreeMap<_, _> = listings
        .iter()
        .filter_map(|row| {
            let (g, s, p) = row.planet_place?;
            Some((row.id, Coordinates::new(g, s, p)))
        })
        .collect();
    let drives = DriveLevels {
        combustion: world.technology(Technology::CombustionDrive),
        impulse: world.technology(Technology::ImpulseDrive),
        hyperspace: world.technology(Technology::HyperspaceDrive),
    };
    for planet in &world.planets {
        let Some(settings) = settings else {
            for id in world.market.iter().map(|offer| offer.id).chain([-1, 0]) {
                world.market_fuel.insert((planet.id, id), -1);
            }
            continue;
        };
        let at = planet.place;
        let origin = Coordinates::new(at.galaxy, at.system, at.position);
        let mut destinations = Vec::new();
        for offer in &world.market {
            let fuel = places.get(&offer.id).and_then(|target| {
                destinations.push(target);
                let ships = trade_carriers(planet, offer.wants_amount)?;
                let mut payment = [0; 3];
                payment[offer.wants] = offer.wants_amount;
                delivery(&origin, target, &ships, payment, drives, settings)
            });
            world
                .market_fuel
                .insert((planet.id, offer.id), fuel.unwrap_or(-1));
        }

        // A median public route limits the effect of distant outliers. When
        // there are no other sellers, budget the full reserve.
        destinations.sort_unstable_by_key(|target| flight_distance(&origin, target));
        let far = farthest(&origin, settings);
        let typical = destinations
            .get(destinations.len() / 2)
            .copied()
            .unwrap_or(&far);
        let ships = if planet.count(Unit::LargeCargo) > 0 {
            [(Unit::LargeCargo, 1)].into()
        } else {
            [(
                Unit::SmallCargo,
                Unit::LargeCargo.spec().cargo / Unit::SmallCargo.spec().cargo,
            )]
            .into()
        };
        for (id, target) in [(-1, &far), (0, typical)] {
            let fuel = delivery(&origin, target, &ships, [0; 3], drives, settings);
            world
                .market_fuel
                .insert((planet.id, id), fuel.unwrap_or(-1));
        }
    }
}

// Match the corner search used for marketplace escrow.
fn farthest(origin: &Coordinates, settings: MovementSettings) -> Coordinates {
    let bounds = settings.planning;
    let mut far = origin.clone();
    for g in [1, bounds.max_galaxies] {
        for s in [1, bounds.max_systems] {
            for p in [1, bounds.max_positions] {
                let corner = Coordinates::new(g, s, p);
                if flight_distance(origin, &corner) > flight_distance(origin, &far) {
                    far = corner;
                }
            }
        }
    }
    far
}

fn delivery(
    origin: &Coordinates,
    target: &Coordinates,
    ships: &BTreeMap<Unit, i64>,
    [metal, crystal, deuterium]: [i64; 3],
    drives: DriveLevels,
    settings: MovementSettings,
) -> Option<i64> {
    let composition = FleetComposition::from_map(
        ships
            .iter()
            .map(|(unit, count)| (unit.key().to_owned(), *count))
            .collect(),
    );
    plan_mission(
        MissionRequest {
            mission_type: FleetMissionType::Trade,
            target_kind: FleetTargetKind::Planet,
            origin,
            target,
            composition: &composition,
            cargo: &Resources::new(metal, crystal, deuterium),
        },
        drives,
        settings,
    )
    .ok()
    .map(|plan| plan.base.fuel_required)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trade_prices_follow_route_and_universe_rules_and_leave_room_for_fuel() {
        let mut settings = MovementSettings::default();
        let drives = DriveLevels::default();
        let origin = Coordinates::new(1, 1, 1);
        let near = Coordinates::new(1, 1, 2);
        let far = farthest(&origin, settings);
        let ships = [(Unit::LargeCargo, 1)].into();
        let cost = |target, settings, amount| {
            delivery(&origin, target, &ships, [0, amount, 0], drives, settings)
        };
        let reserve = cost(&far, settings, 100).unwrap();
        assert!(reserve > cost(&near, settings, 100).unwrap());
        assert_eq!(cost(&near, settings, Unit::LargeCargo.spec().cargo), None);
        settings.planning.fuel_multiplier_milli *= 2;
        assert!(cost(&far, settings, 100).unwrap() > reserve);
    }
}
