//! What a call moves, orders or sends away, as far as its arguments say.
//!
//! The rules of the policy know these numbers like arguments, so that one can
//! say "at most 100 ships" or "at most a million of anything a day".

use game_economy::{Unit, UnitClass};
use platform_policy::Measure;
use serde_json::{json, Map, Value};

use crate::Tool;

/// Beginning of the names under which a rule finds each kind of ship.
const SHIPS: &str = "ships.";

/// Which arguments count for the measures of a tool. Everything that is not
/// here counts for nothing.
#[derive(Debug, Clone, Copy)]
pub struct Moves {
    /// An argument that lists units.
    pub units: Option<&'static str>,
    pub order: Option<Order>,
    /// Arguments that are amounts of a resource.
    pub resources: &'static [&'static str],
    /// What the game works out only when the call runs.
    pub unknown: &'static [Measure],
}

/// One kind of unit and how many of it.
#[derive(Debug, Clone, Copy)]
pub struct Order {
    pub unit: Ordered,
    pub count: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub enum Ordered {
    /// The argument that names it.
    Named(&'static str),
    Always(Unit),
}

pub const NOTHING: Moves = Moves {
    units: None,
    order: None,
    resources: &[],
    unknown: &[],
};

impl Tool {
    /// The units of a call. `None` if the arguments are not valid.
    fn units_of(&self, arguments: &Map<String, Value>) -> Option<Vec<(Unit, u64)>> {
        let mut units = Vec::new();
        if let Some(listed) = self.moves.units.and_then(|name| arguments.get(name)) {
            for (name, count) in listed.as_object()? {
                units.push((Unit::parse(name).ok()?, count.as_i64()?.unsigned_abs()));
            }
        }
        if let Some(order) = self.moves.order {
            let unit = match order.unit {
                Ordered::Always(unit) => unit,
                Ordered::Named(name) => Unit::parse(arguments.get(name)?.as_str()?).ok()?,
            };
            units.push((unit, arguments.get(order.count)?.as_i64()?.unsigned_abs()));
        }
        Some(units)
    }

    /// `None` if the arguments do not tell, or are not valid. A tool that
    /// changes nothing moves nothing.
    pub fn measure(&self, measure: Measure, arguments: &Map<String, Value>) -> Option<u64> {
        if !self.writes {
            return Some(0);
        }
        if self.moves.unknown.contains(&measure) {
            return None;
        }
        let units = self.units_of(arguments)?;
        let mut resources = 0_u64;
        for name in self.moves.resources {
            match arguments.get(*name) {
                None | Some(Value::Null) => {}
                Some(amount) => {
                    resources = resources.saturating_add(amount.as_i64()?.unsigned_abs())
                }
            }
        }
        Some(match measure {
            Measure::Ships => units
                .iter()
                .fold(0, |sum, (_, count)| sum.saturating_add(*count)),
            Measure::Resources => resources,
            Measure::Value => units.iter().fold(resources, |sum, (unit, count)| {
                let cost = unit.spec().cost;
                let price = (cost.metal + cost.crystal + cost.deuterium).unsigned_abs();
                sum.saturating_add(price.saturating_mul(*count))
            }),
        })
    }

    /// The arguments as the rules see them. The numbers worked out here win
    /// over anything the caller may have sent under their names.
    pub(crate) fn arguments_for_rules(&self, arguments: &Map<String, Value>) -> Map<String, Value> {
        let mut seen = arguments.clone();
        seen.retain(|name, _| self.params.iter().any(|param| param.name == name.as_str()));
        if !self.writes {
            return seen;
        }
        for measure in Measure::ALL {
            if let Some(amount) = self.measure(measure, arguments) {
                let amount = i64::try_from(amount).unwrap_or(i64::MAX);
                seen.insert(measure.argument().to_string(), json!(amount));
            }
        }
        if let Some(units) = self.units_of(arguments) {
            for unit in counted_units() {
                let count = units
                    .iter()
                    .filter(|(listed, _)| *listed == unit)
                    .fold(0_u64, |sum, (_, count)| sum.saturating_add(*count));
                let count = i64::try_from(count).unwrap_or(i64::MAX);
                seen.insert(format!("{SHIPS}{}", unit.key()), json!(count));
            }
        }
        seen
    }

    /// Every name that a rule can limit for this tool.
    pub fn names_for_rules(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .params
            .iter()
            .map(|param| param.name.to_string())
            .collect();
        if self.writes {
            names.extend(
                self.measures()
                    .map(|measure| measure.argument().to_string()),
            );
            names.extend(counted_units().map(|unit| format!("{SHIPS}{}", unit.key())));
        }
        names
    }

    /// What a rule can count of this tool.
    pub fn measures(&self) -> impl Iterator<Item = Measure> + '_ {
        Measure::ALL
            .into_iter()
            .filter(|measure| self.writes && !self.moves.unknown.contains(measure))
    }
}

fn counted_units() -> impl Iterator<Item = Unit> {
    Unit::of_class(UnitClass::Ship)
        .chain(Unit::of_class(UnitClass::Defence))
        .chain(Unit::of_class(UnitClass::Missile))
}
