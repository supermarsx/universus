//! Modifiers of production and working time, and what the space dock saves.
//!
//! `gameplay_modifiers` is the one table for officers, boosters and events
//! (ECO-009). Production reads it in `settle`, orders in `settings`.

use std::collections::BTreeMap;

use game_economy::{Building, Unit, UnitClass};
use tokio_postgres::types::Json;
use tokio_postgres::Row;

use crate::cached::{Cached, Transaction};

use super::score::change_score;
use super::settle::{finish_read, lock_planet};
use super::types::{map_write_db_error, parse_id, GameplayCompletionKind, GameplayWriteError};
use crate::Database;

/// What a modifier acts on. The keys are those of `gameplay_modifiers.effect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifierEffect {
    Metal,
    Crystal,
    Deuterium,
    /// Solar plants, fusion reactors and solar satellites.
    Energy,
    Crawler,
    BuildingTime,
    ResearchTime,
    /// Ships, defences and missiles.
    UnitTime,
}

impl ModifierEffect {
    pub const ALL: [Self; 7] = [
        Self::Metal,
        Self::Crystal,
        Self::Deuterium,
        Self::Energy,
        Self::BuildingTime,
        Self::ResearchTime,
        Self::UnitTime,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Metal => "metal",
            Self::Crystal => "crystal",
            Self::Deuterium => "deuterium",
            Self::Energy => "energy",
            Self::Crawler => "crawler",
            Self::BuildingTime => "building_time",
            Self::ResearchTime => "research_time",
            Self::UnitTime => "unit_time",
        }
    }

    fn parse(key: &str) -> Option<Self> {
        if key == "crawler" {
            return Some(Self::Crawler);
        }
        Self::ALL.into_iter().find(|effect| effect.key() == key)
    }
}

/// Whom a modifier helps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifierScope {
    Player(i32),
    Universe(i64),
}

/// Start a modifier now. Percentages of the same effect add up; for a time
/// effect, 100 means twice the speed. `None` lasts until it is ended.
pub async fn start_modifier(
    transaction: &Transaction<'_>,
    scope: ModifierScope,
    effect: ModifierEffect,
    bonus_percent: f64,
    source: &str,
    duration_seconds: Option<i64>,
) -> Result<i64, GameplayWriteError> {
    let (user_id, universe_id) = match scope {
        ModifierScope::Player(id) => (Some(id), None),
        ModifierScope::Universe(id) => (None, Some(id)),
    };
    let seconds = duration_seconds.map(|seconds| seconds as f64);
    transaction
        .query_one(
            "INSERT INTO gameplay_modifiers
                (user_id, universe_id, effect, bonus_percent, source, starts_at, ends_at)
             SELECT $1, $2, $3, $4, $5, clock.at,
                    clock.at + $6::DOUBLE PRECISION * INTERVAL '1 second'
             FROM (SELECT clock_timestamp() AS at) AS clock
             RETURNING id",
            &[
                &user_id,
                &universe_id,
                &effect.key(),
                &bonus_percent,
                &source,
                &seconds,
            ],
        )
        .await
        .map(|row| row.get("id"))
        .map_err(map_write_db_error)
}

/// End a modifier now. What it gave until now stays. Returns whether it ran.
pub async fn end_modifier(
    transaction: &Transaction<'_>,
    modifier_id: i64,
) -> Result<bool, GameplayWriteError> {
    transaction
        .execute(
            "UPDATE gameplay_modifiers SET ends_at = GREATEST(starts_at, clock_timestamp())
             WHERE id = $1 AND (ends_at IS NULL OR ends_at > clock_timestamp())",
            &[&modifier_id],
        )
        .await
        .map(|ended| ended == 1)
        .map_err(map_write_db_error)
}

/// A modifier, timed in seconds after the planet's last update.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TimedBonus {
    pub(crate) effect: ModifierEffect,
    pub(crate) bonus_percent: f64,
    pub(crate) from_seconds: f64,
    /// Infinite if it has no end.
    pub(crate) to_seconds: f64,
    /// In force now. Planets are updated in whole seconds, so the end of an
    /// update can lie before the start of a new modifier.
    pub(crate) active: bool,
}

/// Factors on production.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ProductionBonuses {
    pub(crate) metal: f64,
    pub(crate) crystal: f64,
    pub(crate) deuterium: f64,
    pub(crate) energy: f64,
    pub(crate) crawler: f64,
}

impl ProductionBonuses {
    pub(crate) const NONE: Self = Self {
        metal: 1.0,
        crystal: 1.0,
        deuterium: 1.0,
        energy: 1.0,
        crawler: 1.0,
    };
}

/// Sum of the percentages in force for each resource and energy. Millionths are
/// added as whole numbers, so that starting and ending a bonus leaves nothing.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BonusSums([i64; 5]);

impl BonusSums {
    pub(crate) fn add(&mut self, bonus: &TimedBonus) {
        self.change(bonus, 1);
    }

    pub(crate) fn remove(&mut self, bonus: &TimedBonus) {
        self.change(bonus, -1);
    }

    fn change(&mut self, bonus: &TimedBonus, sign: i64) {
        let index = match bonus.effect {
            ModifierEffect::Metal => 0,
            ModifierEffect::Crystal => 1,
            ModifierEffect::Deuterium => 2,
            ModifierEffect::Energy => 3,
            ModifierEffect::Crawler => 4,
            ModifierEffect::BuildingTime
            | ModifierEffect::ResearchTime
            | ModifierEffect::UnitTime => return,
        };
        self.0[index] += sign * (bonus.bonus_percent * 1e6).round() as i64;
    }

    pub(crate) fn factors(self) -> ProductionBonuses {
        let [metal, crystal, deuterium, energy, crawler] = self
            .0
            .map(|millionths| bonus_factor(millionths as f64 / 1e6));
        ProductionBonuses {
            metal,
            crystal,
            deuterium,
            energy,
            crawler,
        }
    }
}

/// The factors in force now, for the rates a player sees.
pub(crate) fn current_production_bonuses(bonuses: &[TimedBonus]) -> ProductionBonuses {
    let mut sums = BonusSums::default();
    for bonus in bonuses.iter().filter(|bonus| bonus.active) {
        sums.add(bonus);
    }
    sums.factors()
}

/// Together, penalties take away at most nine tenths.
fn bonus_factor(percent: f64) -> f64 {
    (1.0 + percent / 100.0).max(0.1)
}

/// A rate that applies to all planets, or to all of one universe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProductionRate {
    UniverseSpeed,
    Overall,
    OverallProduction,
    All,
    Metal,
    Crystal,
    Deuterium,
}

impl ProductionRate {
    /// Values of `production_rate_changes.rate`.
    fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "universe.speed" => Self::UniverseSpeed,
            "gameplay.overall_multiplier" => Self::Overall,
            "gameplay.overall_production" => Self::OverallProduction,
            "resources.production_multiplier" => Self::All,
            "resources.metal_multiplier" => Self::Metal,
            "resources.crystal_multiplier" => Self::Crystal,
            "resources.deuterium_multiplier" => Self::Deuterium,
            _ => return None,
        })
    }
}

/// A change of a rate, timed like [`TimedBonus`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RateChange {
    pub(crate) rate: ProductionRate,
    pub(crate) at_seconds: f64,
    pub(crate) before: f64,
    pub(crate) after: f64,
}

/// What changed production since a planet's last update.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProductionHistory {
    /// Oldest first.
    pub(crate) changes: Vec<RateChange>,
    pub(crate) bonuses: Vec<TimedBonus>,
}

/// Most rate changes, and most modifiers, that one update takes into account.
/// The work grows with their number and not with the time that has passed. A
/// planet that missed more counts the time before the oldest of them at the
/// rate that this one replaced.
pub(crate) const HISTORY_LIMIT: i64 = 10_000;

/// The two questions of [`production_history_of`], for a planet and
/// [`HISTORY_LIMIT`]. The changes, the newest first:
///
/// Before a merge brought the planet to its universe, the speed of the old one
/// applied; the merge itself is a change of speed.
pub(crate) const RATE_CHANGES: &str = "SELECT change.rate, change.value_before, change.value_after,
            EXTRACT(EPOCH FROM play_elapsed(planet.universe_id, planet.last_resource_update, change.changed_at))
                ::DOUBLE PRECISION AS at_seconds
     FROM planets AS planet
     LEFT JOIN universe_merges AS came
       ON came.id = planet.merge_id AND came.switched_at > planet.last_resource_update
     CROSS JOIN LATERAL (
         SELECT entry.id, entry.rate, entry.value_before, entry.value_after,
                entry.changed_at
         FROM production_rate_changes AS entry
         WHERE entry.changed_at > planet.last_resource_update
           AND (entry.universe_id IS NULL
                OR (entry.universe_id = planet.universe_id
                    AND (came.id IS NULL OR entry.changed_at > came.switched_at))
                OR (entry.universe_id = came.source_id
                    AND entry.changed_at <= came.switched_at))
         UNION ALL
         SELECT 0, 'universe.speed', came.source_speed, came.target_speed, came.switched_at
         WHERE came.id IS NOT NULL
     ) AS change
     WHERE planet.id = $1
     ORDER BY change.changed_at DESC, change.id DESC LIMIT $2";

/// Modifiers that touch the time since the planet's last update. Those of a
/// universe end or begin for a planet with its merge.
pub(crate) const TIMED_BONUSES: &str = "SELECT modifier.effect, modifier.bonus_percent,
            EXTRACT(EPOCH FROM play_elapsed(planet.universe_id, planet.last_resource_update, period.starts_at))
                ::DOUBLE PRECISION AS from_seconds,
            EXTRACT(EPOCH FROM play_elapsed(planet.universe_id, planet.last_resource_update, period.ends_at))
                ::DOUBLE PRECISION AS to_seconds,
            (period.ends_at IS NULL OR period.ends_at > clock_timestamp()) AS active
     FROM planets AS planet
     LEFT JOIN universe_merges AS came
       ON came.id = planet.merge_id AND came.switched_at > planet.last_resource_update
     JOIN gameplay_modifiers AS modifier
       ON modifier.user_id = planet.user_id
       OR modifier.universe_id = planet.universe_id
       OR modifier.universe_id = came.source_id
     CROSS JOIN LATERAL (
         SELECT CASE WHEN modifier.universe_id = planet.universe_id
                     THEN GREATEST(modifier.starts_at, came.switched_at)
                     ELSE modifier.starts_at END AS starts_at,
                CASE WHEN modifier.universe_id = came.source_id
                     THEN LEAST(modifier.ends_at, came.switched_at)
                     ELSE modifier.ends_at END AS ends_at
     ) AS period
     WHERE planet.id = $1 AND period.starts_at <= clock_timestamp()
       AND (period.ends_at IS NULL
            OR (period.ends_at > planet.last_resource_update
                AND period.ends_at > period.starts_at))
     ORDER BY period.ends_at DESC NULLS FIRST, modifier.id DESC LIMIT $2";

/// Clip scheduled rates and temporary events to the planet's actual stays.
/// Keep future day boundaries for near-term queue estimates. Never ask the
/// play calendar to walk an open-ended or centuries-long interval.
pub(crate) const EVENT_RATES: &str = "
    SELECT e.temporary, rule.key,
        CASE WHEN rule.key='gameplay.overall_production' THEN (rule.value::boolean)::int::double precision
             ELSE rule.value::double precision END AS value,
        EXTRACT(epoch FROM play_elapsed(p.universe_id,p.last_resource_update,span.begins))::double precision AS begins,
        CASE WHEN span.ends > statement_timestamp()+interval '90 days' THEN 'Infinity'::double precision
             ELSE EXTRACT(epoch FROM play_elapsed(p.universe_id,p.last_resource_update,span.ends))::double precision
        END AS ends,
        EXTRACT(epoch FROM play_elapsed(p.universe_id,p.last_resource_update,statement_timestamp()))::double precision AS elapsed
    FROM planets p
    LEFT JOIN universe_merges m ON m.id=p.merge_id AND m.switched_at > p.last_resource_update
    CROSS JOIN LATERAL (
        SELECT true AS temporary,id,universe_id,rule_overrides,starts_at,ends_at
        FROM event_rule_periods WHERE universe_id IN (p.universe_id,m.source_id)
          AND ends_at > p.last_resource_update AND starts_at <= statement_timestamp()
        UNION ALL
        SELECT false,id,universe_id,rule_overrides,starts_at,ends_at
        FROM scheduled_rate_periods WHERE universe_id IN (p.universe_id,m.source_id)
          AND (user_id IS NULL OR user_id=p.user_id)
          AND ends_at > p.last_resource_update AND starts_at <= statement_timestamp()+interval '90 days'
    ) e
    CROSS JOIN LATERAL (
        SELECT CASE WHEN e.universe_id=p.universe_id THEN greatest(e.starts_at,m.switched_at)
                    ELSE e.starts_at END AS begins,
               CASE WHEN e.universe_id=m.source_id THEN least(e.ends_at,m.switched_at)
                    ELSE e.ends_at END AS ends
    ) span
    CROSS JOIN LATERAL jsonb_each_text(e.rule_overrides) rule
    WHERE p.id=$1 AND span.ends > span.begins
      AND rule.key IN ('gameplay.overall_multiplier','gameplay.overall_production',
                       'resources.production_multiplier','resources.metal_multiplier',
                       'resources.crystal_multiplier','resources.deuterium_multiplier')
    ORDER BY span.begins DESC, e.id DESC LIMIT $2";

#[derive(Clone, Copy)]
pub(super) struct RatePeriod {
    pub(super) begins: f64,
    pub(super) ends: f64,
    pub(super) value: f64,
    /// Playable seconds from now to expiry, only for a currently active period.
    pub(super) remaining: Option<f64>,
}

impl ProductionHistory {
    /// Event scheduling excludes overlapping periods for each key. Walk base
    /// changes once in date order. Changes during an override affect the rate
    /// restored on expiry, never production inside the override.
    pub(super) fn overlay_rate(
        &mut self,
        rate: ProductionRate,
        base: f64,
        periods: impl Iterator<Item = RatePeriod>,
    ) -> Option<RateChange> {
        let changes = std::mem::take(&mut self.changes);
        let mut ordinary = changes
            .iter()
            .filter(|c| c.rate == rate)
            .copied()
            .peekable();
        let mut underlying = ordinary.peek().map_or(base, |c| c.before);
        self.changes
            .extend(changes.iter().copied().filter(|c| c.rate != rate));
        let mut expiry = None;
        for period in periods {
            while let Some(change) = ordinary.next_if(|c| c.at_seconds <= period.begins) {
                underlying = change.after;
                self.changes.push(change);
            }
            self.changes.push(RateChange {
                rate,
                at_seconds: period.begins,
                before: underlying,
                after: period.value,
            });
            while let Some(change) = ordinary.next_if(|c| c.at_seconds <= period.ends) {
                underlying = change.after;
            }
            let restore = RateChange {
                rate,
                at_seconds: period.ends,
                before: period.value,
                after: underlying,
            };
            if let Some(remaining) = period.remaining {
                expiry = Some(RateChange {
                    at_seconds: remaining,
                    ..restore
                });
            } else {
                self.changes.push(restore);
            }
        }
        self.changes.extend(ordinary);
        expiry
    }

    pub(super) fn apply_rate_periods(
        &mut self,
        events: &[Row],
        settings: &[Row],
    ) -> Result<Vec<RateChange>, GameplayWriteError> {
        let Some(first) = events.first() else {
            return Ok(Vec::new());
        };
        let elapsed: f64 = first.get("elapsed");
        // The schedule replaces ordinary settings first. A temporary event
        // then masks both, including steps crossed while it was active.
        let mut by_key = BTreeMap::<(bool, String), Vec<RatePeriod>>::new();
        for row in events.iter().rev() {
            by_key
                .entry((row.get("temporary"), row.get("key")))
                .or_default()
                .push(RatePeriod {
                    begins: row.get("begins"),
                    ends: row.get("ends"),
                    value: row.get("value"),
                    remaining: None,
                });
        }
        let mut expiries = Vec::new();
        for ((_, key), periods) in by_key {
            let rate = ProductionRate::parse(&key).ok_or_else(|| {
                GameplayWriteError::Database(format!("unknown event rate: {key}"))
            })?;
            let base = settings
                .iter()
                .find(|row| row.get::<_, &str>("parameter_key") == key)
                .and_then(|row| {
                    let raw = row.get::<_, &str>("base_value").trim();
                    match raw {
                        "true" if rate == ProductionRate::OverallProduction => Some(1.0),
                        "false" if rate == ProductionRate::OverallProduction => Some(0.0),
                        _ => raw.parse::<f64>().ok(),
                    }
                })
                .filter(|value| value.is_finite())
                .ok_or_else(|| GameplayWriteError::Database(format!("invalid base rate: {key}")))?;
            self.overlay_rate(rate, base, periods.into_iter());
        }
        self.changes.retain(|change| {
            if change.at_seconds <= elapsed {
                return true;
            }
            if change.at_seconds.is_finite() {
                expiries.push(RateChange {
                    at_seconds: change.at_seconds - elapsed,
                    ..*change
                });
            }
            false
        });
        expiries.sort_by(|a, b| a.at_seconds.total_cmp(&b.at_seconds));
        Ok(expiries)
    }
}

/// What [`RATE_CHANGES`] and [`TIMED_BONUSES`] have found.
pub(crate) fn production_history_of(
    rows: &[Row],
    bonuses: &[Row],
) -> Result<ProductionHistory, GameplayWriteError> {
    let changes = rows
        .iter()
        .rev()
        .map(|row| {
            let key = row.get::<_, String>("rate");
            Ok(RateChange {
                rate: ProductionRate::parse(&key).ok_or_else(|| {
                    GameplayWriteError::Database(format!("unknown production rate: {key}"))
                })?,
                at_seconds: row.get("at_seconds"),
                before: row.get("value_before"),
                after: row.get("value_after"),
            })
        })
        .collect::<Result<_, GameplayWriteError>>()?;
    let bonuses = bonuses
        .iter()
        .map(|row| {
            Ok(TimedBonus {
                effect: read_effect(row)?,
                bonus_percent: row.get("bonus_percent"),
                from_seconds: row.get("from_seconds"),
                to_seconds: row
                    .get::<_, Option<f64>>("to_seconds")
                    .unwrap_or(f64::INFINITY),
                active: row.get("active"),
            })
        })
        .collect::<Result<_, GameplayWriteError>>()?;
    Ok(ProductionHistory { changes, bonuses })
}

/// The factors in force now on the planets of these players, by planet. One that
/// is missing has none.
pub(crate) async fn active_production_bonuses(
    transaction: &Transaction<'_>,
    user_ids: &[i32],
) -> Result<BTreeMap<i32, ProductionBonuses>, GameplayWriteError> {
    let rows = transaction
        .query(
            "SELECT planet.id, modifier.effect, modifier.bonus_percent
             FROM gameplay_modifiers AS modifier
             JOIN planets AS planet
               ON planet.user_id = modifier.user_id OR planet.universe_id = modifier.universe_id
             WHERE planet.user_id = ANY($1)
               AND modifier.effect IN ('metal', 'crystal', 'deuterium', 'energy', 'crawler')
               AND modifier.starts_at <= clock_timestamp()
               AND (modifier.ends_at IS NULL OR modifier.ends_at > clock_timestamp())",
            &[&user_ids],
        )
        .await
        .map_err(map_write_db_error)?;
    let mut sums: BTreeMap<i32, BonusSums> = BTreeMap::new();
    for row in &rows {
        sums.entry(row.get("id")).or_default().add(&TimedBonus {
            effect: read_effect(row)?,
            bonus_percent: row.get("bonus_percent"),
            from_seconds: 0.0,
            to_seconds: f64::INFINITY,
            active: true,
        });
    }
    Ok(sums
        .into_iter()
        .map(|(planet, sums)| (planet, sums.factors()))
        .collect())
}

/// How much faster than normal a player works at this moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GameplayWorkSpeeds {
    pub building: f64,
    pub research: f64,
    pub units: f64,
}

pub(crate) async fn load_work_speeds(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<GameplayWorkSpeeds, GameplayWriteError> {
    let rows = transaction
        .query(
            "SELECT modifier.effect, SUM(modifier.bonus_percent) AS bonus_percent
             FROM users AS player
             JOIN gameplay_modifiers AS modifier
               ON modifier.user_id = player.id OR modifier.universe_id = player.universe_id
             WHERE player.id = $1 AND modifier.starts_at <= clock_timestamp()
               AND (modifier.ends_at IS NULL OR modifier.ends_at > clock_timestamp())
             GROUP BY modifier.effect",
            &[&user_id],
        )
        .await
        .map_err(map_write_db_error)?;
    let mut speeds = GameplayWorkSpeeds {
        building: 1.0,
        research: 1.0,
        units: 1.0,
    };
    for row in &rows {
        let factor = bonus_factor(row.get("bonus_percent"));
        match read_effect(row)? {
            ModifierEffect::BuildingTime => speeds.building = factor,
            ModifierEffect::ResearchTime => speeds.research = factor,
            ModifierEffect::UnitTime => speeds.units = factor,
            ModifierEffect::Metal
            | ModifierEffect::Crystal
            | ModifierEffect::Deuterium
            | ModifierEffect::Energy
            | ModifierEffect::Crawler => {}
        }
    }
    Ok(speeds)
}

fn read_effect(row: &tokio_postgres::Row) -> Result<ModifierEffect, GameplayWriteError> {
    let key = row.get::<_, String>("effect");
    ModifierEffect::parse(&key)
        .ok_or_else(|| GameplayWriteError::Database(format!("unknown modifier effect: {key}")))
}

/// How long the ships in a space dock can be claimed.
pub const DOCK_CLAIM_SECONDS: i64 = 72 * 60 * 60;

/// Ships of `lost` that a dock of this level saves (BLD-011): 25% plus 2.5
/// points for each level, at most 50%, of each type, rounded down.
pub fn dock_recovery(level: i32, lost: i64) -> i64 {
    if level <= 0 || lost <= 0 {
        return 0;
    }
    let permille = (250 + 25 * i128::from(level)).min(500);
    (i128::from(lost) * permille / 1_000) as i64
}

/// Keeps part of the ships a defender lost at a planet for its space dock, and
/// returns what was kept. Leave these out of the debris field.
///
/// Call it in the battle's transaction, with the planet locked. Lower the
/// score by all losses: a claim gives the points of the saved ships back.
pub async fn save_ships_in_dock(
    transaction: &Transaction<'_>,
    planet_id: i32,
    destroyed: &[(Unit, i64)],
) -> Result<Vec<(Unit, i64)>, GameplayWriteError> {
    let planet = transaction
        .query_opt(
            "SELECT user_id, COALESCE(space_dock, 0) AS level FROM planets WHERE id = $1",
            &[&planet_id],
        )
        .await
        .map_err(map_write_db_error)?
        .ok_or(GameplayWriteError::NotFound)?;
    let level = planet.get::<_, i32>("level");
    let saved = destroyed
        .iter()
        .filter(|(unit, _)| unit.class() == UnitClass::Ship && unit.spec().is_mobile())
        .map(|(unit, count)| (*unit, dock_recovery(level, *count)))
        .filter(|(_, count)| *count > 0)
        .collect::<Vec<_>>();
    if saved.is_empty() {
        return Ok(saved);
    }
    let ships = saved
        .iter()
        .map(|(unit, count)| (unit.key(), *count))
        .collect::<BTreeMap<_, _>>();
    transaction
        .execute(
            "INSERT INTO space_dock_wrecks (planet_id, user_id, ships, expires_at)
             VALUES ($1, $2, $3,
                     clock_timestamp() + $4::DOUBLE PRECISION * INTERVAL '1 second')",
            &[
                &planet_id,
                &planet.get::<_, i32>("user_id"),
                &Json(&ships),
                &(DOCK_CLAIM_SECONDS as f64),
            ],
        )
        .await
        .map_err(map_write_db_error)?;
    Ok(saved)
}

/// Ships waiting in a space dock.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameplayDockRow {
    pub level: i32,
    pub ships: BTreeMap<String, i64>,
    /// When the first of them are lost; `None` if there are none.
    pub expires_in_seconds: Option<i64>,
}

impl Database {
    pub async fn gameplay_space_dock(
        &self,
        user_id: &str,
        planet_id: &str,
    ) -> Result<GameplayDockRow, GameplayWriteError> {
        let (user_id, planet_id) = (parse_id(user_id)?, parse_id(planet_id)?);
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        let planet = lock_planet(
            &transaction,
            user_id,
            planet_id,
            Building::SpaceDock.column(game_economy::Location::Planet),
        )
        .await?;
        let dock = open_wrecks(&transaction, planet_id).await?.0;
        finish_read(transaction)
            .await
            .map_err(GameplayWriteError::Database)?;
        Ok(GameplayDockRow {
            level: planet.current_level.unwrap_or(0),
            ..dock
        })
    }

    /// Put the ships in the dock back on the planet. Returns them.
    pub async fn gameplay_claim_dock_ships(
        &self,
        user_id: &str,
        planet_id: &str,
    ) -> Result<BTreeMap<String, i64>, GameplayWriteError> {
        let (owner, planet_id) = (parse_id(user_id)?, parse_id(planet_id)?);
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        let planet = lock_planet(&transaction, owner, planet_id, None).await?;
        planet.refuse_vacation()?;
        let (dock, wrecks) = open_wrecks(&transaction, planet_id).await?;
        if dock.ships.is_empty() {
            return Err(GameplayWriteError::Conflict(
                "There are no ships in the space dock".to_string(),
            ));
        }
        let mut resources = 0_i128;
        for (key, count) in &dock.ships {
            let unit = Unit::parse(key)
                .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
            transaction
                .execute(
                    &format!(
                        "UPDATE planets SET {unit} = COALESCE({unit}, 0) + $2::BIGINT
                         WHERE id = $1"
                    ),
                    &[&planet_id, count],
                )
                .await
                .map_err(map_write_db_error)?;
            let cost = unit.spec().cost;
            resources +=
                (i128::from(cost.metal) + i128::from(cost.crystal) + i128::from(cost.deuterium))
                    * i128::from(*count);
        }
        transaction
            .execute(
                "UPDATE space_dock_wrecks SET claimed_at = now() WHERE id = ANY($1)",
                &[&wrecks],
            )
            .await
            .map_err(map_write_db_error)?;
        change_score(
            &transaction,
            owner,
            GameplayCompletionKind::Shipyard,
            resources,
        )
        .await?;
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(dock.ships)
    }
}

/// Unclaimed ships of a locked planet and the ids of their rows.
async fn open_wrecks(
    transaction: &Transaction<'_>,
    planet_id: i32,
) -> Result<(GameplayDockRow, Vec<i64>), GameplayWriteError> {
    let rows = transaction
        .query(
            "SELECT id, ships,
                    CEIL(EXTRACT(EPOCH FROM expires_at - clock_timestamp()))::BIGINT AS remaining
             FROM space_dock_wrecks
             WHERE planet_id = $1 AND claimed_at IS NULL AND expires_at > clock_timestamp()
             ORDER BY expires_at, id
             FOR UPDATE",
            &[&planet_id],
        )
        .await
        .map_err(map_write_db_error)?;
    let mut dock = GameplayDockRow {
        expires_in_seconds: rows.first().map(|row| row.get("remaining")),
        ..GameplayDockRow::default()
    };
    for row in &rows {
        let Json(ships) = row.get::<_, Json<BTreeMap<String, i64>>>("ships");
        for (key, count) in ships {
            let total = dock.ships.entry(key).or_insert(0);
            *total = total.saturating_add(count);
        }
    }
    Ok((dock, rows.iter().map(|row| row.get("id")).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dock_saves_a_growing_share_up_to_half() {
        assert_eq!(dock_recovery(0, 1_000), 0);
        assert_eq!(dock_recovery(1, 1_000), 275);
        assert_eq!(dock_recovery(10, 1_000), 500);
        assert_eq!(dock_recovery(30, 1_000), 500);
        assert_eq!(dock_recovery(1, 3), 0, "rounded down");
        assert_eq!(dock_recovery(10, i64::MAX), i64::MAX / 2);
    }

    #[test]
    fn bonuses_of_one_effect_add_up_and_never_stop_production() {
        let bonus = |bonus_percent| TimedBonus {
            effect: ModifierEffect::Metal,
            bonus_percent,
            from_seconds: 0.0,
            to_seconds: 9.0,
            active: true,
        };
        let factors = current_production_bonuses(&[bonus(10.0), bonus(30.0)]);
        assert_eq!((factors.metal, factors.crystal), (1.4, 1.0));
        assert_eq!(
            current_production_bonuses(&[bonus(-90.0), bonus(-90.0)]).metal,
            0.1
        );
        let mut sums = BonusSums::default();
        sums.add(&bonus(0.1));
        sums.add(&bonus(0.2));
        sums.remove(&bonus(0.1));
        sums.remove(&bonus(0.2));
        assert_eq!(sums.factors(), ProductionBonuses::NONE);
    }
}
