//! Stock, units, buildings and Dark Matter of a player (ACT-006, ACT-007).

use std::collections::BTreeMap;

use game_economy::{Building, Unit};
use serde_json::{json, Map, Value};

use super::{tell_player, Done, StaffPlace, Work};
use crate::gameplay::buildings::no_room_for;
use crate::gameplay::queue::add_resources;
use crate::gameplay::settings::scale_price;
use crate::gameplay::site::{lock_site, Site};
use crate::{change_score, check_unit_capacity, GameplayCompletionKind, StaffError};

/// Far more than anybody owns, and far from the end of the columns.
const MAX_CHANGE: i64 = 1_000_000_000_000_000;
const MAX_UNITS_CHANGE: i64 = 1_000_000_000;
const MAX_BUILDING_LEVEL: i32 = 100;

impl From<StaffPlace> for Site {
    fn from(place: StaffPlace) -> Self {
        match place {
            StaffPlace::Planet(id) => Self::Planet(id),
            StaffPlace::Moon(id) => Self::Moon(id),
        }
    }
}

fn describe(place: StaffPlace) -> Value {
    match place {
        StaffPlace::Planet(id) => json!({"planetId": id}),
        StaffPlace::Moon(id) => json!({"moonId": id}),
    }
}

async fn owner_of(work: &Work<'_>, place: StaffPlace) -> Result<i32, StaffError> {
    let row = match place {
        StaffPlace::Planet(id) => {
            work.transaction
                .query_opt("SELECT user_id FROM planets WHERE id = $1", &[&id])
                .await?
        }
        StaffPlace::Moon(id) => {
            work.transaction
                .query_opt(
                    "SELECT user_id FROM moons WHERE id = $1 AND destroyed_at IS NULL",
                    &[&id],
                )
                .await?
        }
    };
    let owner: i32 = row.ok_or(StaffError::NotFound)?.get("user_id");
    // As every order does: no vacation or ban begins meanwhile.
    work.transaction
        .execute(
            "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&owner],
        )
        .await?;
    Ok(owner)
}

pub(super) async fn adjust_resources(
    work: &Work<'_>,
    place: StaffPlace,
    change: [i64; 3],
) -> Result<Done, StaffError> {
    if change == [0; 3] {
        return Err(StaffError::Invalid("nothing_to_change"));
    }
    if change.iter().any(|amount| amount.abs() > MAX_CHANGE) {
        return Err(StaffError::Invalid("amount"));
    }
    let owner = owner_of(work, place).await?;
    let site = Site::from(place);
    // Credits what was produced until now, so the result is what the page shows.
    let stock = lock_site(work.transaction, owner, site, None).await?;
    let before = [stock.metal, stock.crystal, stock.deuterium];
    let after: [i64; 3] = std::array::from_fn(|index| before[index].saturating_add(change[index]));
    if after.iter().any(|amount| *amount < 0) {
        return Err(StaffError::Conflict("below_zero"));
    }
    add_resources(work.transaction, site, change).await?;
    let stock_json = |[metal, crystal, deuterium]: [i64; 3]| {
        let mut stock = describe(place);
        stock["metal"] = metal.into();
        stock["crystal"] = crystal.into();
        stock["deuterium"] = deuterium.into();
        stock
    };
    tell_player(
        work.transaction,
        owner,
        "resources_adjusted",
        "Your resources were adjusted",
        &format!(
            "Metal {:+}, crystal {:+}, deuterium {:+}. Reason: {}",
            change[0], change[1], change[2], work.reason
        ),
        json!({"place": describe(place), "metal": change[0], "crystal": change[1],
               "deuterium": change[2], "reason": work.reason}),
    )
    .await?;
    Ok(Done::new(stock_json(before), stock_json(after)))
}

pub(super) async fn adjust_units(
    work: &Work<'_>,
    place: StaffPlace,
    changes: &BTreeMap<String, i64>,
) -> Result<Done, StaffError> {
    if changes.is_empty() || changes.values().any(|count| *count == 0) {
        return Err(StaffError::Invalid("nothing_to_change"));
    }
    if changes.values().any(|count| count.abs() > MAX_UNITS_CHANGE) {
        return Err(StaffError::Invalid("amount"));
    }
    let owner = owner_of(work, place).await?;
    let site = Site::from(place);
    let changes = changes
        .iter()
        .map(|(key, count)| {
            Unit::parse(key)
                .ok()
                .filter(|unit| site.can_build(*unit))
                .map(|unit| (unit, *count))
                .ok_or(StaffError::Invalid("unit"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let silo = lock_site(
        work.transaction,
        owner,
        site,
        site.building_column("missile_silo"),
    )
    .await?
    .current_level
    .unwrap_or_default();
    let table = site.table();
    let columns = site
        .stored_units()
        .map(|unit| format!("COALESCE({unit}, 0)::BIGINT AS {unit}"))
        .collect::<Vec<_>>()
        .join(", ");
    let row = work
        .transaction
        .query_one(
            &format!("SELECT {columns} FROM {table} WHERE id = $1"),
            &[&site.id()],
        )
        .await?;
    let mut held: BTreeMap<&str, i64> = site
        .stored_units()
        .map(|unit| (unit.key(), row.get(unit.key())))
        .collect();
    let (mut before, mut after) = (Map::new(), Map::new());
    let mut spent = 0_i128;
    // Removals first: they may make room in the silo.
    let mut changes = changes;
    changes.sort_by_key(|(_, count)| *count);
    for (unit, count) in &changes {
        let have = held.get(unit.key()).copied().unwrap_or_default();
        let will_have = have + count;
        if will_have < 0 {
            return Err(StaffError::Conflict("below_zero"));
        }
        if *count > 0 {
            check_unit_capacity(*unit, *count, silo, |unit| {
                held.get(unit.key()).copied().unwrap_or_default()
            })
            .map_err(|_| StaffError::Conflict("no_room"))?;
        }
        held.insert(unit.key(), will_have);
        before.insert(unit.key().to_string(), have.into());
        after.insert(unit.key().to_string(), will_have.into());
        let cost = unit.spec().cost;
        spent += (i128::from(cost.metal) + i128::from(cost.crystal) + i128::from(cost.deuterium))
            * i128::from(*count);
        work.transaction
            .execute(
                &format!("UPDATE {table} SET {unit} = COALESCE({unit}, 0) + $2 WHERE id = $1"),
                &[&site.id(), count],
            )
            .await?;
    }
    // Units count for the score as when they are built or destroyed.
    let points = change_score(
        work.transaction,
        owner,
        GameplayCompletionKind::Shipyard,
        spent,
    )
    .await?;
    // Satellites change the energy.
    lock_site(work.transaction, owner, site, None).await?;
    let facts: Map<String, Value> = changes
        .iter()
        .map(|(unit, count)| (unit.key().to_string(), (*count).into()))
        .collect();
    tell_player(
        work.transaction,
        owner,
        "units_adjusted",
        "Your units were adjusted",
        &format!("Reason: {}", work.reason),
        json!({"place": describe(place), "units": facts, "reason": work.reason}),
    )
    .await?;
    let place = describe(place);
    Ok(Done::new(
        json!({"place": place, "units": before}),
        json!({"place": place, "units": after, "points": points}),
    ))
}

/// Sets a level. What the levels cost counts for the score, and is kept as
/// completed orders, so that giving up the colony takes the same points back.
pub(super) async fn set_building(
    work: &Work<'_>,
    place: StaffPlace,
    building: &str,
    level: i32,
) -> Result<Done, StaffError> {
    let owner = owner_of(work, place).await?;
    let site = Site::from(place);
    let known = Building::parse(building).map_err(|_| StaffError::Invalid("building"))?;
    let column = site
        .building_column(known.key())
        .ok_or(StaffError::Invalid("building"))?;
    if !(0..=MAX_BUILDING_LEVEL).contains(&level) {
        return Err(StaffError::Invalid("level"));
    }
    let stock = lock_site(work.transaction, owner, site, Some(column)).await?;
    let old = stock.current_level.unwrap_or_default();
    if old == level {
        return Err(StaffError::Conflict("no_change"));
    }
    let open: bool = work
        .transaction
        .query_one(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM construction_queue
                     WHERE {here} AND status IN ('queued', 'processing', 'waiting')) AS open",
                here = site.orders()
            ),
            &[&site.id()],
        )
        .await?
        .get("open");
    if open {
        return Err(StaffError::Conflict("orders_running"));
    }
    let mut spent = 0_i128;
    if level > old {
        let more = BTreeMap::from([(known.key().to_string(), level - old - 1)]);
        if no_room_for(work.transaction, site, &more, known.key())
            .await?
            .is_some()
        {
            return Err(StaffError::Conflict("no_free_field"));
        }
        let (planet_id, moon_id, location) = site.order_location();
        for next in old + 1..=level {
            let cost = known
                .cost(next)
                .map(|cost| scale_price(cost, stock.economy.building_cost_multiplier))
                .map_err(|_| StaffError::Invalid("level"))?;
            spent += i128::from(cost.metal) + i128::from(cost.crystal) + i128::from(cost.deuterium);
            work.transaction
                .execute(
                    "INSERT INTO construction_queue
                        (planet_id, moon_id, location_type, building_type, level, start_time,
                         end_time, metal_cost, crystal_cost, deuterium_cost, status, paid,
                         completed_at)
                     VALUES ($1, $2, $3, $4, $5, now(), now(), $6, $7, $8, 'completed', FALSE,
                             now())",
                    &[
                        &planet_id,
                        &moon_id,
                        &location,
                        &known.key(),
                        &next,
                        &cost.metal,
                        &cost.crystal,
                        &cost.deuterium,
                    ],
                )
                .await?;
        }
    } else {
        let gone = work
            .transaction
            .query(
                &format!(
                    "UPDATE construction_queue SET status = 'cancelled'
                     WHERE {here} AND status = 'completed' AND building_type = $2 AND level > $3
                     RETURNING metal_cost, crystal_cost, deuterium_cost",
                    here = site.orders()
                ),
                &[&site.id(), &known.key(), &level],
            )
            .await?;
        for row in &gone {
            for cost in ["metal_cost", "crystal_cost", "deuterium_cost"] {
                spent -= i128::from(row.get::<_, i64>(cost));
            }
        }
    }
    work.transaction
        .execute(
            &format!(
                "UPDATE {table} SET {column} = $2 WHERE id = $1",
                table = site.table()
            ),
            &[&site.id(), &level],
        )
        .await?;
    let points = change_score(
        work.transaction,
        owner,
        GameplayCompletionKind::Building,
        spent,
    )
    .await?;
    lock_site(work.transaction, owner, site, None).await?;
    tell_player(
        work.transaction,
        owner,
        "building_adjusted",
        "A building was changed",
        &format!("Reason: {}", work.reason),
        json!({"place": describe(place), "building": known.key(), "from": old, "to": level,
               "reason": work.reason}),
    )
    .await?;
    let place = describe(place);
    Ok(Done::new(
        json!({"place": place, "building": known.key(), "level": old}),
        json!({"place": place, "building": known.key(), "level": level, "points": points}),
    ))
}

pub(super) async fn adjust_dark_matter(
    work: &Work<'_>,
    user_id: i32,
    amount: i32,
) -> Result<Done, StaffError> {
    if amount == 0 {
        return Err(StaffError::Invalid("nothing_to_change"));
    }
    let row = work
        .transaction
        .query_opt(
            "SELECT COALESCE(dark_matter, 0) AS balance, universe_id
             FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let before: i32 = row.get("balance");
    let after = before
        .checked_add(amount)
        .ok_or(StaffError::Invalid("amount"))?;
    if after < 0 {
        return Err(StaffError::Conflict("below_zero"));
    }
    work.transaction
        .execute(
            "UPDATE users SET dark_matter = $2 WHERE id = $1",
            &[&user_id, &after],
        )
        .await?;
    let entry: i64 = work
        .transaction
        .query_one(
            "INSERT INTO dark_matter_ledger
                (universe_id, user_id, amount, balance_after, kind, reason, staff_id)
             VALUES ($1, $2, $3, $4, 'staff_adjustment', $5, $6) RETURNING id",
            &[
                &row.get::<_, i64>("universe_id"),
                &user_id,
                &amount,
                &after,
                &work.reason,
                &work.staff_id,
            ],
        )
        .await?
        .get("id");
    tell_player(
        work.transaction,
        user_id,
        "dark_matter_adjusted",
        "Your Dark Matter was adjusted",
        &format!("{amount:+}. Reason: {}", work.reason),
        json!({"amount": amount, "balance": after, "reason": work.reason}),
    )
    .await?;
    Ok(Done::new(
        json!({"darkMatter": before}),
        json!({"darkMatter": after, "ledgerEntryId": entry}),
    ))
}
