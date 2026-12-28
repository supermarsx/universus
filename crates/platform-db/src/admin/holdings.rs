//! Stock, units, buildings and Dark Matter of a player (ACT-006, ACT-007).

use std::collections::BTreeMap;

use game_economy::{Building, Unit};
use serde_json::{json, Map, Value};

use super::{tell_player, Done, StaffPlace, Work};
use crate::gameplay::buildings::no_room_for;
use crate::gameplay::queue::add_resources;
use crate::gameplay::settings::scale_price;
use crate::gameplay::site::{lock_site, Site};
use crate::premium::{post_entry, NewEntry};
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
    if owner == work.staff_id && level < old {
        return Err(StaffError::OwnAccount);
    }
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

/// Research changes apply to the whole account. Keep the same completed-order
/// history as normal research so recounts and later corrections agree.
pub(super) async fn set_research(
    work: &Work<'_>,
    user_id: i32,
    technology: &str,
    expected: i32,
    level: i32,
) -> Result<Done, StaffError> {
    use game_economy::Technology;
    let tech = Technology::parse(technology).map_err(|_| StaffError::Invalid("input"))?;
    let column = tech.column();
    if !(0..=100).contains(&level) {
        return Err(StaffError::Invalid("level"));
    }
    let tx = work.transaction;
    tx.query_opt(
        "SELECT id FROM users WHERE id=$1 AND privacy_erased_at IS NULL
                  AND NOT privacy_erasure_pending AND deleted_at IS NULL FOR NO KEY UPDATE",
        &[&user_id],
    )
    .await?
    .ok_or(StaffError::NotFound)?;
    let planets = tx
        .query(
            "SELECT id FROM planets WHERE user_id=$1 ORDER BY id FOR UPDATE",
            &[&user_id],
        )
        .await?;
    let home: i32 = planets.first().ok_or(StaffError::NotFound)?.get(0);
    // Settle all production using the old technology before changing any level.
    let stock = lock_site(tx, user_id, Site::Planet(home), None).await?;
    for planet in planets.iter().skip(1) {
        lock_site(tx, user_id, Site::Planet(planet.get(0)), None).await?;
    }
    // Match gameplay's site-before-research lock order on both planets and moons.
    if level < expected {
        tx.query(
            "SELECT id FROM moons WHERE user_id=$1 AND destroyed_at IS NULL ORDER BY id FOR UPDATE",
            &[&user_id],
        )
        .await?;
    }
    let old: i32 = tx
        .query_opt(
            &format!("SELECT COALESCE({column},0) FROM research WHERE user_id=$1 FOR UPDATE"),
            &[&user_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?
        .get(0);
    if expected != old {
        return Err(StaffError::Conflict("changed_meanwhile"));
    }
    if level == old {
        return Err(StaffError::Conflict("no_change"));
    }
    let active: bool = tx
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM research_queue
                       WHERE user_id=$1 AND status IN ('queued','processing','waiting'))",
            &[&user_id],
        )
        .await?
        .get(0);
    if active {
        return Err(StaffError::Conflict("orders_running"));
    }
    if level < old {
        if tech == Technology::Astrophysics
            && planets.len() as i64 > crate::fleet::launch::planet_limit(level)
        {
            return Err(StaffError::Conflict("state_changed"));
        }
        // Do not withdraw prerequisites from active production or deployed fleets.
        let busy: bool = tx.query_one(
            "SELECT EXISTS (SELECT 1 FROM fleets WHERE user_id=$1 AND status IN ('outbound','holding','returning'))
               OR EXISTS (
                   SELECT 1 FROM (
                       SELECT planet_id,moon_id FROM construction_queue WHERE status IN ('queued','processing','waiting')
                       UNION ALL
                       SELECT planet_id,moon_id FROM shipyard_queue WHERE status IN ('queued','processing','waiting')
                   ) AS q
                   WHERE q.planet_id IN (SELECT id FROM planets WHERE user_id=$1)
                      OR q.moon_id IN (SELECT id FROM moons WHERE user_id=$1 AND destroyed_at IS NULL)
               )", &[&user_id]).await?.get(0);
        if busy {
            return Err(StaffError::Conflict("orders_running"));
        }
    }
    let mut spent = 0_i128;
    if level > old {
        for next in old + 1..=level {
            let cost = scale_price(
                tech.cost(next).map_err(|_| StaffError::Invalid("level"))?,
                stock.economy.research_cost_multiplier,
            );
            let sum = cost
                .metal
                .checked_add(cost.crystal)
                .and_then(|v| v.checked_add(cost.deuterium))
                .ok_or(StaffError::Invalid("level"))?;
            spent += i128::from(sum);
            tx.execute("INSERT INTO research_queue(user_id,planet_id,research_type,level,end_time,metal_cost,crystal_cost,deuterium_cost,energy_required,status,completed_at)
                        VALUES ($1,$2,$3,$4,now(),$5,$6,$7,$8,'completed',now())",
                &[&user_id,&home,&tech.key(),&next,&cost.metal,&cost.crystal,&cost.deuterium,&cost.energy]).await?;
        }
    } else {
        for row in tx
            .query(
                "UPDATE research_queue SET status='cancelled' WHERE user_id=$1
                         AND research_type IN ($2,$3) AND level>$4 AND status='completed'
                         RETURNING metal_cost,crystal_cost,deuterium_cost",
                &[&user_id, &tech.key(), &column, &level],
            )
            .await?
        {
            for index in 0..3 {
                spent -= i128::from(row.get::<_, i64>(index));
            }
        }
    }
    tx.execute(
        &format!("UPDATE research SET {column}=$2 WHERE user_id=$1"),
        &[&user_id, &level],
    )
    .await?;
    if tech == Technology::EnergyTechnology {
        for planet in &planets {
            lock_site(tx, user_id, Site::Planet(planet.get(0)), None).await?;
        }
    }
    let points = change_score(tx, user_id, GameplayCompletionKind::Research, spent).await?;
    tell_player(
        tx,
        user_id,
        "research_adjusted",
        json!({"technology":tech.key(),"from":old,"to":level,"reason":work.reason}),
    )
    .await?;
    Ok(Done::new(
        json!({"technology":tech.key(),"level":old}),
        json!({"technology":tech.key(),"level":level,"points":points}),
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
    let before: i32 = work
        .transaction
        .query_opt(
            "SELECT dark_matter FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?
        .get("dark_matter");
    let after = before
        .checked_add(amount)
        .ok_or(StaffError::Invalid("amount"))?;
    // A balance that a refund made negative can still be raised.
    if after < 0 && amount < 0 {
        return Err(StaffError::Conflict("below_zero"));
    }
    let entry = NewEntry {
        user_id,
        amount,
        kind: "staff_adjustment",
        reference: None,
        note: Some(work.reason),
        staff_id: Some(work.staff_id),
    };
    let posted = post_entry(work.transaction, &entry)
        .await?
        .ok_or(StaffError::NotFound)?;
    tell_player(
        work.transaction,
        user_id,
        "dark_matter_adjusted",
        json!({"amount": amount, "balance": after, "reason": work.reason}),
    )
    .await?;
    Ok(Done::new(
        json!({"darkMatter": before}),
        json!({"darkMatter": after, "ledgerEntryId": posted.id}),
    ))
}
