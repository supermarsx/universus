//! Forward simulation of the scheduler's pay-at-start building queue.
//! A single read-only snapshot keeps resources, paid flags and timers consistent.
use super::super::{
    buildings::{building_times, OPEN_MOON_ORDERS, OPEN_ORDERS},
    site::Site,
    types::{parse_optional_id, GameplayQueueRow},
};
use super::{
    accrue, calculate_resource_materialization, planet_accrual, read_materialization_error,
    ProductionHistory, ResourceAccrualSnapshot,
};
use crate::{Database, DbResult};
use game_economy::Building;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct EstimatedStock {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct QueueShortfall {
    #[serde(flatten)]
    pub resources: EstimatedStock,
    pub energy: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueResourceEstimate {
    pub status: &'static str,
    pub paid: bool,
    pub starts_in_seconds: Option<i64>,
    pub finishes_in_seconds: Option<i64>,
    pub cost: EstimatedStock,
    pub before: Option<EstimatedStock>,
    pub after: Option<EstimatedStock>,
    pub completion: Option<EstimatedStock>,
    pub shortfall: Option<QueueShortfall>,
}

pub struct EstimatedBuildingOrder {
    pub order: GameplayQueueRow,
    pub estimate: Option<QueueResourceEstimate>,
}

struct Projection {
    stock: EstimatedStock,
    // Moons have neither production nor transferable energy from their planet.
    planet: Option<ResourceAccrualSnapshot>,
    history: ProductionHistory,
    elapsed: i64,
    dropped: BTreeSet<Building>,
}

impl Projection {
    fn energy(&self) -> DbResult<i64> {
        match self.planet {
            Some(snapshot) => Ok(calculate_resource_materialization(snapshot)?.energy),
            None => Ok(0),
        }
    }

    fn advance(&mut self, building: Building, level: i32, seconds: i64) -> DbResult<()> {
        self.produce(seconds)?;
        self.planet = self
            .planet
            .map(|snapshot| snapshot.with_level(building, level));
        Ok(())
    }

    fn produce(&mut self, seconds: i64) -> DbResult<()> {
        if let Some(mut snapshot) = self.planet {
            // Advance stock without applying a level change while the yard is busy. Preserve fractional units
            // and let the normal settlement split it at fuel and bonus expiry.
            snapshot.metal = self.stock.metal;
            snapshot.crystal = self.stock.crystal;
            snapshot.deuterium = self.stock.deuterium;
            snapshot.elapsed_seconds = seconds as f64;
            for bonus in &mut self.history.bonuses {
                bonus.active = bonus.to_seconds > snapshot.elapsed_seconds;
            }
            // Only apply expiries reached in this interval. Subsequent
            // queue entries inherit the effective rate at its completion.
            let reached = self
                .history
                .changes
                .partition_point(|c| c.at_seconds <= snapshot.elapsed_seconds);
            let mut pending = self.history.changes.split_off(reached);
            let result = accrue(snapshot, &self.history)?;
            for change in &mut pending {
                change.at_seconds -= snapshot.elapsed_seconds;
            }
            self.history.changes = pending;
            self.history.bonuses.retain(|bonus| bonus.active);
            for bonus in &mut self.history.bonuses {
                bonus.to_seconds -= snapshot.elapsed_seconds;
            }
            self.stock = EstimatedStock {
                metal: result.metal.units,
                crystal: result.crystal.units,
                deuterium: result.deuterium.units,
            };
            self.planet = Some(result.settled);
        }
        Ok(())
    }

    fn estimate(
        &mut self,
        order: &GameplayQueueRow,
        paid: bool,
        cost: EstimatedStock,
        energy: i64,
        seconds: i64,
        active_seconds: i64,
    ) -> DbResult<QueueResourceEstimate> {
        let building = Building::parse(&order.item_type).map_err(|e| e.to_string())?;
        let mut result = QueueResourceEstimate {
            paid,
            cost,
            status: "skipped",
            starts_in_seconds: None,
            finishes_in_seconds: None,
            before: None,
            after: None,
            completion: None,
            shortfall: None,
        };
        let waiting = order.status == "waiting";
        if self.dropped.contains(&building) {
            return Ok(result);
        }
        result.status = if waiting { "ready" } else { "active" };
        if waiting {
            result.starts_in_seconds = Some(self.elapsed);
            result.before = Some(self.stock);
            if !paid {
                let need = |price: i64, available: i64| price.saturating_sub(available).max(0);
                let missing = EstimatedStock {
                    metal: need(cost.metal, self.stock.metal),
                    crystal: need(cost.crystal, self.stock.crystal),
                    deuterium: need(cost.deuterium, self.stock.deuterium),
                };
                let energy = need(energy, self.energy()?);
                if missing.metal > 0 || missing.crystal > 0 || missing.deuterium > 0 || energy > 0 {
                    // As pay_and_start_building: no time or resources spent.
                    self.dropped.insert(building);
                    result.status = "short";
                    result.shortfall = Some(QueueShortfall {
                        resources: missing,
                        energy,
                    });
                    return Ok(result);
                }
                self.stock.metal -= cost.metal;
                self.stock.crystal -= cost.crystal;
                self.stock.deuterium -= cost.deuterium;
            }
            result.after = Some(self.stock);
        }
        self.elapsed = self.elapsed.saturating_add(seconds);
        self.advance(
            building,
            order.target_level.unwrap_or_default(),
            active_seconds,
        )?;
        result.completion = Some(self.stock);
        result.finishes_in_seconds = Some(self.elapsed);
        Ok(result)
    }
}

impl Database {
    pub async fn planet_build_queue_with_estimates(
        &self,
        user: &str,
        planet: &str,
    ) -> DbResult<Option<Vec<EstimatedBuildingOrder>>> {
        let (Some(owner), Some(id)) = (parse_optional_id(user), parse_optional_id(planet)) else {
            return Ok(None);
        };
        self.estimated_queue(owner, Site::Planet(id)).await
    }

    pub async fn moon_build_queue_with_estimates(
        &self,
        user: &str,
        moon: i32,
    ) -> DbResult<Option<Vec<EstimatedBuildingOrder>>> {
        let Some(owner) = parse_optional_id(user) else {
            return Ok(None);
        };
        self.estimated_queue(owner, Site::Moon(moon)).await
    }

    async fn estimated_queue(
        &self,
        owner: i32,
        site: Site,
    ) -> DbResult<Option<Vec<EstimatedBuildingOrder>>> {
        let mut client = self.pool.get().await.map_err(|e| e.to_string())?;
        let tx = client
            .build_transaction()
            .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await
            .map_err(|e| e.to_string())?;
        let sql = match site {
            Site::Planet(_) => "SELECT p.id, CASE WHEN u.play_hours->>'pauseGameplay'='true' THEN
                (SELECT ceil(extract(epoch FROM play_elapsed(p.universe_id, now(), q.end_time)))::bigint
                 FROM construction_queue q WHERE q.location_type='planet' AND q.planet_id=p.id
                     AND q.status='queued' AND q.paused_at IS NULL LIMIT 1)
                END AS active_seconds
                FROM planets p JOIN universes u ON u.id=p.universe_id WHERE p.id=$1 AND p.user_id=$2",
            Site::Moon(_) => {
                "SELECT metal, crystal, deuterium FROM moons
                              WHERE id = $1 AND user_id = $2 AND destroyed_at IS NULL"
            }
        };
        let Some(place) = tx
            .query_opt(sql, &[&site.id(), &owner])
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let orders = match site {
            Site::Planet(_) => OPEN_ORDERS,
            Site::Moon(_) => OPEN_MOON_ORDERS,
        };
        let rows = tx
            .query(orders, &[&owner, &site.id()])
            .await
            .map_err(|e| e.to_string())?;
        if rows.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let (stock, planet, history, paused) = match site {
            Site::Planet(id) => {
                let (now, current, _, history) = planet_accrual(&tx, owner, id, None, false)
                    .await
                    .map_err(read_materialization_error)?;
                (
                    EstimatedStock {
                        metal: now.metal,
                        crystal: now.crystal,
                        deuterium: now.deuterium,
                    },
                    Some(current.settled),
                    history,
                    now.on_vacation,
                )
            }
            Site::Moon(_) => (
                EstimatedStock {
                    metal: place.get("metal"),
                    crystal: place.get("crystal"),
                    deuterium: place.get("deuterium"),
                },
                None,
                ProductionHistory::default(),
                false,
            ),
        };
        tx.commit().await.map_err(|e| e.to_string())?;
        let mut projection = Projection {
            stock,
            planet,
            history,
            elapsed: 0,
            dropped: BTreeSet::new(),
        };
        let mut paused = paused;
        let mut queue = Vec::with_capacity(rows.len());
        for (row, (order, seconds, yard)) in rows.iter().zip(building_times(&rows)) {
            paused |= order.status == "paused";
            let cost = EstimatedStock {
                metal: row.get("metal_cost"),
                crystal: row.get("crystal_cost"),
                deuterium: row.get("deuterium_cost"),
            };
            let estimate = if paused {
                None
            } else {
                if yard > projection.elapsed {
                    projection.produce(yard - projection.elapsed)?;
                    projection.elapsed = yard;
                }
                // A running order includes wall-clock closures. Waiting
                // orders already store their original active duration.
                let active_seconds = if matches!(site, Site::Planet(_)) && order.status == "queued"
                {
                    place
                        .get::<_, Option<i64>>("active_seconds")
                        .unwrap_or(seconds)
                        .clamp(0, seconds)
                } else {
                    seconds
                };
                Some(projection.estimate(
                    &order,
                    row.get("paid"),
                    cost,
                    row.get("energy_required"),
                    seconds,
                    active_seconds,
                )?)
            };
            queue.push(EstimatedBuildingOrder { order, estimate });
        }
        Ok(Some(queue))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::accrual_snapshot;
    use super::*;
    use crate::gameplay::effects::{ModifierEffect, TimedBonus};

    fn forecast(mut snapshot: ResourceAccrualSnapshot) -> Projection {
        snapshot.elapsed_seconds = 0.0;
        Projection {
            stock: EstimatedStock {
                metal: snapshot.metal,
                crystal: snapshot.crystal,
                deuterium: snapshot.deuterium,
            },
            planet: Some(snapshot),
            history: ProductionHistory::default(),
            elapsed: 0,
            dropped: BTreeSet::new(),
        }
    }

    #[test]
    fn storage_only_increases_after_the_upgrade_finishes() {
        let mut snapshot = accrual_snapshot();
        snapshot.metal_storage = 1;
        let old = game_economy::storage_capacity(1);
        snapshot.metal = old - 1;
        let mut plan = forecast(snapshot);
        plan.advance(Building::MetalStorage, 2, 3600).unwrap();
        assert_eq!(plan.stock.metal, old);
        plan.advance(Building::MetalMine, 2, 3600).unwrap();
        assert!(plan.stock.metal > old);
    }

    #[test]
    fn fusion_runs_out_then_the_next_solar_plant_restores_power() {
        let mut snapshot = accrual_snapshot();
        snapshot.solar_plant = 0;
        snapshot.fusion_reactor = 6;
        snapshot.deuterium = 5;
        snapshot.deuterium_synthesizer = 0;
        let mut plan = forecast(snapshot);
        plan.advance(Building::MetalMine, 2, 3600).unwrap();
        assert_eq!(plan.stock.deuterium, 0);
        assert!(plan.stock.metal > 1030);
        let at_empty = plan.stock.metal;
        plan.advance(Building::SolarPlant, 5, 3600).unwrap();
        assert_eq!(plan.stock.metal - at_empty, 30);
        plan.advance(Building::CrystalMine, 2, 3600).unwrap();
        assert!(plan.stock.metal - at_empty > 60);
    }

    #[test]
    fn the_event_production_rate_expires_halfway_through_the_second_order() {
        use crate::gameplay::effects::{ProductionRate, RateChange};
        let mut snapshot = accrual_snapshot();
        snapshot.metal_mine = 0;
        snapshot.settings.all = 3.0;
        let mut plan = forecast(snapshot);
        plan.history.changes.push(RateChange {
            rate: ProductionRate::All,
            at_seconds: 5400.0,
            before: 3.0,
            after: 1.0,
        });
        for (level, expected) in [(1, 90), (2, 60), (3, 30)] {
            let at_start = plan.stock.metal;
            plan.advance(Building::RoboticsFactory, level, 3600)
                .unwrap();
            assert_eq!(plan.stock.metal - at_start, expected);
        }
    }

    #[test]
    fn a_bonus_expires_inside_the_second_interval() {
        let mut snapshot = accrual_snapshot();
        snapshot.solar_plant = 10;
        let mut plan = forecast(snapshot);
        plan.history.bonuses.push(TimedBonus {
            effect: ModifierEffect::Metal,
            bonus_percent: 100.0,
            from_seconds: 0.0,
            to_seconds: 5400.0,
            active: true,
        });
        let mut gain = vec![];
        for level in 1..=3 {
            let at_start = plan.stock.metal;
            plan.advance(Building::RoboticsFactory, level, 3600)
                .unwrap();
            gain.push(plan.stock.metal - at_start);
        }
        assert!(gain[0] > gain[1] && gain[1] > gain[2], "{gain:?}");
    }
}
