//! Where an order is carried out: a planet or a moon.
//!
//! Both have a stock, building levels, units and queues of their own. Only a
//! planet produces anything, so only a planet has to be brought up to date.

use game_economy::{Building, Location, Unit, UnitClass};
use tokio_postgres::Row;

use crate::cached::{Cached, Transaction};

use super::settle::{load_economy_settings, lock_planet, LockedPlanet};
use super::types::{map_write_db_error, GameplayWriteError};

const PLANET_ORDERS: &str = "location_type = 'planet' AND planet_id = $1";
const MOON_ORDERS: &str = "location_type = 'moon' AND moon_id = $1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Site {
    Planet(i32),
    Moon(i32),
}

impl Site {
    /// From a row with `planet_id` and `moon_id`, where the second is set only
    /// for a moon.
    pub(crate) fn from_row(row: &Row) -> Self {
        match row.get::<_, Option<i32>>("moon_id") {
            Some(moon_id) => Self::Moon(moon_id),
            None => Self::Planet(row.get("planet_id")),
        }
    }

    pub(crate) const fn id(self) -> i32 {
        match self {
            Self::Planet(id) | Self::Moon(id) => id,
        }
    }

    pub(crate) const fn moon_id(self) -> Option<i32> {
        match self {
            Self::Planet(_) => None,
            Self::Moon(id) => Some(id),
        }
    }

    pub(crate) const fn location(self) -> Location {
        match self {
            Self::Planet(_) => Location::Planet,
            Self::Moon(_) => Location::Moon,
        }
    }

    pub(crate) const fn table(self) -> &'static str {
        match self {
            Self::Planet(_) => "planets",
            Self::Moon(_) => "moons",
        }
    }

    /// For the player.
    pub(crate) const fn noun(self) -> &'static str {
        match self {
            Self::Planet(_) => "planet",
            Self::Moon(_) => "moon",
        }
    }

    /// Restricts rows of the building or unit queue to this site, whose id is
    /// the parameter `$1`.
    pub(crate) const fn orders(self) -> &'static str {
        match self {
            Self::Planet(_) => PLANET_ORDERS,
            Self::Moon(_) => MOON_ORDERS,
        }
    }

    /// The columns `planet_id`, `moon_id` and `location_type` of an order here.
    pub(crate) const fn order_location(self) -> (Option<i32>, Option<i32>, &'static str) {
        match self {
            Self::Planet(id) => (Some(id), None, "planet"),
            Self::Moon(id) => (None, Some(id), "moon"),
        }
    }

    /// Column of a building's level, if it can stand here.
    pub(crate) fn building_column(self, key: &str) -> Option<&'static str> {
        Building::ALL
            .iter()
            .find(|building| building.key() == key)?
            .column(self.location())
    }

    /// Units this site has a column for.
    pub(crate) fn stored_units(self) -> impl Iterator<Item = Unit> {
        let moon = self.moon_id().is_some();
        Unit::ALL.iter().copied().filter(move |unit| {
            !(moon && (unit.class() == UnitClass::Missile || *unit == Unit::Excavator))
        })
    }

    /// Whether the shipyard here can build `unit`. A moon has no silo, and a
    /// satellite or excavator would do nothing there (MOO-015).
    pub(crate) fn can_build(self, unit: Unit) -> bool {
        match self {
            Self::Planet(_) => true,
            Self::Moon(_) => buildable_on_moon(unit),
        }
    }
}

/// MOO-015.
pub fn buildable_on_moon(unit: Unit) -> bool {
    unit.class() != UnitClass::Missile && !matches!(unit, Unit::SolarSatellite | Unit::Excavator)
}

/// Lock a site of this player with its stock up to date. A destroyed moon is
/// `NotFound`.
pub(crate) async fn lock_site(
    transaction: &Transaction<'_>,
    user_id: i32,
    site: Site,
    level_column: Option<&str>,
) -> Result<LockedPlanet, GameplayWriteError> {
    let moon_id = match site {
        Site::Planet(planet_id) => {
            return lock_planet(transaction, user_id, planet_id, level_column).await
        }
        Site::Moon(moon_id) => moon_id,
    };
    let level = level_column
        .map(|column| format!("{column} AS current_level,"))
        .unwrap_or_default();
    let row = transaction
        .query_opt(
            &format!(
                "SELECT {level} metal, crystal, deuterium, universe_id FROM moons
                 WHERE id = $1 AND user_id = $2 AND destroyed_at IS NULL
                 FOR UPDATE"
            ),
            &[&moon_id, &user_id],
        )
        .await
        .map_err(map_write_db_error)?
        .ok_or(GameplayWriteError::NotFound)?;
    Ok(LockedPlanet {
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        // A moon has no energy balance (MOO-017).
        energy: 0,
        current_level: level_column.map(|_| {
            row.get::<_, Option<i32>>("current_level")
                .unwrap_or_default()
        }),
        // A new statement, as the first may have waited for the lock.
        on_vacation: transaction
            .query_one("SELECT vacation_mode FROM users WHERE id = $1", &[&user_id])
            .await
            .map_err(map_write_db_error)?
            .get("vacation_mode"),
        economy: load_economy_settings(transaction, row.get("universe_id")).await?,
        depot_per_hour: 0,
        loot_fraction: None,
    })
}

/// Lock a site without touching its stock.
pub(crate) async fn lock_site_row(
    transaction: &Transaction<'_>,
    site: Site,
) -> Result<(), GameplayWriteError> {
    let table = site.table();
    transaction
        .query_opt(
            &format!("SELECT id FROM {table} WHERE id = $1 FOR UPDATE"),
            &[&site.id()],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}

/// Lock the moons of a player, in the order of their ids, so that no order on
/// them is given or completed meanwhile.
pub(crate) async fn lock_owned_moons(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), GameplayWriteError> {
    transaction
        .query(
            "SELECT id FROM moons WHERE user_id = $1 AND destroyed_at IS NULL
             ORDER BY id FOR UPDATE",
            &[&user_id],
        )
        .await
        .map(|_| ())
        .map_err(map_write_db_error)
}
