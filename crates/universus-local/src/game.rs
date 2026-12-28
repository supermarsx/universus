use game_economy::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    key: String,
    ends: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colony {
    pub name: String,
    pub speed: i32,
    pub stock: [f64; 3],
    updated: u64,
    levels: BTreeMap<String, i32>,
    order: Option<Order>,
    pub revision: u64,
}

struct Plan {
    cost: Cost,
    seconds: u64,
    missing: Vec<String>,
    group: &'static str,
}

impl Colony {
    pub fn new(now: u64) -> Self {
        Self {
            name: "New Terra".into(),
            speed: 100,
            stock: [5000., 3000., 1000.],
            updated: now,
            levels: BTreeMap::new(),
            order: None,
            revision: 0,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.updated > 253402300799
            || self.revision > 9007199254740991
            || self.name.trim().is_empty()
            || self.name.chars().count() > 48
            || self.name.chars().any(char::is_control)
            || !(1..=10000).contains(&self.speed)
            || self
                .stock
                .iter()
                .any(|v| !v.is_finite() || !(0.0..=1e15).contains(v))
            || self.levels.iter().any(|(k, v)| {
                !(0..=Self::maximum(k)).contains(v) || !Self::keys().any(|key| key == k)
            })
            || self.order.as_ref().is_some_and(|o| {
                o.ends > 253402300799
                    || self.level(&o.key) >= Self::maximum(&o.key)
                    || !Self::keys().any(|k| k == o.key)
            })
        {
            return Err(
                "Invalid save. Check the colony name, speed, resource balances, levels and order."
                    .into(),
            );
        }
        Ok(())
    }
    fn keys() -> impl Iterator<Item = &'static str> {
        Building::ALL
            .iter()
            .filter(|b| b.allowed_on(Location::Planet))
            .map(|b| b.key())
            .chain(Technology::ALL.iter().map(|t| t.key()))
            .chain(
                Unit::ALL
                    .iter()
                    .filter(|u| u.class() != UnitClass::Missile)
                    .map(|u| u.key()),
            )
    }
    fn maximum(key: &str) -> i32 {
        if Unit::parse(key).is_ok() {
            1_000_000_000
        } else {
            50
        }
    }
    fn level(&self, key: &str) -> i32 {
        self.levels.get(key).copied().unwrap_or_default()
    }
    fn rates(&self) -> ([f64; 3], f64) {
        let l = |k| self.level(k);
        let m = l("metal_mine");
        let c = l("crystal_mine");
        let d = l("deuterium_synthesizer");
        let f = if self.stock[2] > 0.0 {
            l("fusion_reactor")
        } else {
            0
        };
        let power = solar_plant_energy(l("solar_plant"))
            + solar_satellite_energy(l("solar_satellite"), 60)
            + fusion_reactor_energy(f, l("energy_technology"));
        let demand = metal_mine_energy_consumption(m)
            + crystal_mine_energy_consumption(c)
            + deuterium_synthesizer_energy_consumption(d);
        let ratio = if demand > 0.0 {
            (power / demand).min(1.0)
        } else {
            1.0
        };
        let s = self.speed;
        (
            [
                30. * s as f64 + metal_production(m, s) * ratio,
                15. * s as f64 + crystal_production(c, s) * ratio,
                deuterium_production(d, 60, s) * ratio
                    - fusion_reactor_deuterium_consumption(f) * s as f64,
            ],
            power - demand,
        )
    }
    fn accrue(&mut self, now: u64) {
        let elapsed = now.saturating_sub(self.updated) as f64 / 3600.;
        let (rates, _) = self.rates();
        for (i, key) in ["metal_storage", "crystal_storage", "deuterium_tank"]
            .iter()
            .enumerate()
        {
            let cap = storage_capacity(self.level(key).min(40)) as f64;
            self.stock[i] = (self.stock[i] + rates[i] * elapsed).clamp(0., cap.max(self.stock[i]));
        }
        self.updated = now.max(self.updated);
    }
    pub fn advance(&mut self, now: u64) {
        if self.order.as_ref().is_some_and(|o| o.ends <= now) {
            let done = self.order.take().unwrap();
            self.accrue(done.ends);
            *self.levels.entry(done.key).or_default() += 1;
            self.revision += 1;
        }
        self.accrue(now);
    }
    fn plan(&self, key: &str) -> Option<Plan> {
        let l = |k| self.level(k);
        if l(key) >= Self::maximum(key) {
            return None;
        }
        let n = l(key) + 1;
        let nano = l("nanite_factory");
        let (cost, time, req, group) = if let Ok(b) = Building::parse(key) {
            let c = b.cost(n).ok()?;
            (
                c,
                building_construction_time(
                    c.metal as f64,
                    c.crystal as f64,
                    l("robotics_factory"),
                    nano,
                    self.speed,
                ),
                b.requirements(),
                "Buildings",
            )
        } else if let Ok(t) = Technology::parse(key) {
            let c = t.cost(n).ok()?;
            (
                c,
                research_time(
                    c.metal as f64,
                    c.crystal as f64,
                    l("research_lab"),
                    self.speed,
                ),
                t.requirements(),
                "Research",
            )
        } else {
            let u = Unit::parse(key).ok()?;
            let spec = u.spec();
            if spec.max_per_location.is_some_and(|max| i64::from(n) > max) {
                return None;
            }
            let c = spec.cost;
            (
                c,
                shipyard_construction_time(
                    c.metal as f64,
                    c.crystal as f64,
                    l("shipyard"),
                    nano,
                    self.speed,
                ),
                spec.requirements,
                if u.class() == UnitClass::Ship {
                    "Shipyard"
                } else {
                    "Defenses"
                },
            )
        };
        let mut missing: Vec<_> = missing_requirements(req, |b| l(b.key()), |t| l(t.key()))
            .iter()
            .map(|r| r.to_string().replace('_', " "))
            .collect();
        for (i, (k, price)) in [
            ("metal", cost.metal),
            ("crystal", cost.crystal),
            ("deuterium", cost.deuterium),
        ]
        .iter()
        .enumerate()
        {
            if self.stock[i] < *price as f64 {
                missing.push(format!("{} {k}", *price - self.stock[i] as i64))
            }
        }
        if cost.energy > 0 && self.rates().1 < cost.energy as f64 {
            missing.push(format!("{} available energy", cost.energy))
        }
        Some(Plan {
            cost,
            seconds: time.ceil() as u64,
            missing,
            group,
        })
    }
    pub fn cancel(&mut self) -> Result<(), String> {
        let pending = self.order.as_ref().ok_or("The queue is empty.")?;
        let cost = self.plan(&pending.key).ok_or("Order unavailable.")?.cost;
        for (balance, amount) in
            self.stock
                .iter_mut()
                .zip([cost.metal, cost.crystal, cost.deuterium])
        {
            *balance += amount as f64;
        }
        self.order = None;
        self.revision += 1;
        Ok(())
    }
    pub fn order(&mut self, key: &str) -> Result<(), String> {
        if self.order.is_some() {
            return Err("Construction is busy.".into());
        }
        let plan = Self::keys()
            .find(|k| *k == key)
            .and_then(|k| self.plan(k))
            .ok_or("Unknown or unavailable order.")?;
        if !plan.missing.is_empty() {
            return Err(plan.missing.join(", "));
        }
        let c = plan.cost;
        for (v, cost) in self.stock.iter_mut().zip([c.metal, c.crystal, c.deuterium]) {
            *v -= cost as f64
        }
        self.order = Some(Order {
            key: key.into(),
            ends: self.updated.saturating_add(plan.seconds),
        });
        self.revision += 1;
        Ok(())
    }
    pub fn view(&self) -> Value {
        let items:Vec<_>=Self::keys().filter_map(|k|{
            let p=self.plan(k)?;
            Some(json!({"key":k,"level":self.level(k),"group":p.group,"seconds":p.seconds,"cost":p.cost,"missing":p.missing}))
        }).collect();
        let (rates, power) = self.rates();
        json!({"colony":self,"items":items,"rates":rates,"power":power})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_returns_the_price_only_once() {
        let mut colony = Colony::new(1);
        let before = colony.stock;
        colony.order("solar_plant").unwrap();
        colony.cancel().unwrap();
        assert_eq!(colony.stock, before);
        assert!(colony.cancel().is_err());
        assert_eq!(colony.revision, 2);
        colony.order("solar_plant").unwrap();
        colony.advance(300);
        assert!(colony.cancel().is_err());
        assert_eq!(colony.level("solar_plant"), 1);
    }
    #[test]
    fn paid_once_across_restart() {
        let mut c = Colony::new(100);
        assert!(c.order("jump_gate").is_err());
        assert!(c.order("destroyer").is_err());
        c.order("solar_plant").unwrap();
        assert!(c.order("metal_mine").is_err());
        let mut restored: Colony =
            serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        restored.advance(110);
        restored.advance(150);
        assert_eq!(restored.level("solar_plant"), 1);
        assert!(restored.stock[0] > c.stock[0]);
        assert!(restored.order("metal_mine").is_ok());
    }
    #[test]
    fn balances_and_speed_are_checked() {
        let mut c = Colony::new(1);
        c.stock = [0.; 3];
        assert!(c.order("metal_mine").is_err());
        c.speed = 0;
        assert!(c.validate().is_err());
    }
}
