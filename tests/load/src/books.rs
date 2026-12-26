//! Reads the books that ledger.sql kept, and says what they cannot explain.

use std::collections::BTreeMap;

use serde_json::{json, Value};
use tokio_postgres::Client;

use crate::game::Game;

type Rows = Result<Vec<Value>, tokio_postgres::Error>;

async fn rows(owner: &Client, sql: &str) -> Rows {
    let sql = format!("SELECT to_jsonb(found) FROM ({sql}) AS found");
    let rows = owner.query(&sql, &[]).await?;
    Ok(rows.iter().map(|row| row.get(0)).collect())
}

/// Transactions in which resources came from nowhere or went nowhere. Cargo
/// goes down with the ships that carried it, so a loss is explained where the
/// same transaction destroyed ships, and only up to what fleets carried.
const RESOURCES: &str = "
    WITH moves AS (
        SELECT tx, sum(metal) AS metal, sum(crystal) AS crystal, sum(deuterium) AS deuterium,
               -LEAST(sum(metal) FILTER (WHERE account = 'fleet'), 0) AS fleet_metal,
               -LEAST(sum(crystal) FILTER (WHERE account = 'fleet'), 0) AS fleet_crystal,
               -LEAST(sum(deuterium) FILTER (WHERE account = 'fleet'), 0) AS fleet_deuterium,
               jsonb_agg(jsonb_build_array(account, place, metal, crystal, deuterium)) AS entries
        FROM load_ledger.stock GROUP BY tx)
    SELECT *, metal <= 0 AND crystal <= 0 AND deuterium <= 0
              AND -metal <= fleet_metal AND -crystal <= fleet_crystal
              AND -deuterium <= fleet_deuterium
              AND EXISTS (SELECT 1 FROM load_ledger.units AS units WHERE units.tx = moves.tx
                          AND account IN ('destroyed', 'lost')) AS sunk
    FROM moves WHERE (metal, crystal, deuterium) <> (0, 0, 0)";

const UNITS: &str = "
    SELECT tx, unit, sum(amount) AS amount,
           jsonb_agg(jsonb_build_array(account, place, amount)) AS entries
    FROM load_ledger.units GROUP BY tx, unit HAVING sum(amount) <> 0";

/// The stock at the end against the stock at the start and the books between.
const INVENTORY: &str = "
    SELECT account, now.metal - early.metal - COALESCE(moved.metal, 0) AS metal,
           now.crystal - early.crystal - COALESCE(moved.crystal, 0) AS crystal,
           now.deuterium - early.deuterium - COALESCE(moved.deuterium, 0) AS deuterium
    FROM (SELECT account, COALESCE(metal, 0) AS metal, COALESCE(crystal, 0) AS crystal,
                 COALESCE(deuterium, 0) AS deuterium FROM load_ledger.inventory()) AS now
    JOIN (SELECT account, COALESCE(metal, 0) AS metal, COALESCE(crystal, 0) AS crystal,
                 COALESCE(deuterium, 0) AS deuterium FROM load_ledger.opening) AS early
         USING (account)
    LEFT JOIN (SELECT account, sum(metal) AS metal, sum(crystal) AS crystal,
                      sum(deuterium) AS deuterium FROM load_ledger.stock GROUP BY account) AS moved
         USING (account)
    WHERE (now.metal - early.metal, now.crystal - early.crystal, now.deuterium - early.deuterium)
          <> (COALESCE(moved.metal, 0), COALESCE(moved.crystal, 0), COALESCE(moved.deuterium, 0))";

const UNIT_INVENTORY: &str = "
    SELECT account, unit, COALESCE(now.amount, 0) - COALESCE(early.amount, 0)
                          - COALESCE(moved.amount, 0) AS amount
    FROM load_ledger.unit_inventory() AS now
    FULL JOIN load_ledger.opening_units AS early USING (account, unit)
    FULL JOIN (SELECT account, unit, sum(amount) AS amount FROM load_ledger.units
               WHERE account IN ('planet', 'moon', 'fleet', 'listing', 'dock')
               GROUP BY account, unit) AS moved USING (account, unit)
    WHERE COALESCE(now.amount, 0) - COALESCE(early.amount, 0) <> COALESCE(moved.amount, 0)";

/// Dark Matter: the wallet, its history, and the orders and purchases.
const DARK_MATTER: &[(&str, &str)] = &[
    (
        "a transaction moved Dark Matter without a reason",
        "SELECT tx, user_id, sum(amount) AS amount FROM load_ledger.dark_matter
         GROUP BY tx, user_id HAVING sum(amount) <> 0",
    ),
    (
        "a wallet differs from its history",
        "SELECT users.id, users.dark_matter, sum(entry.amount) AS history
         FROM users JOIN dark_matter_ledger AS entry ON entry.user_id = users.id
         GROUP BY users.id HAVING users.dark_matter <> sum(entry.amount)",
    ),
    (
        "a purchase took another amount than its price",
        "SELECT purchase.id, purchase.price, taken.amount
         FROM premium_purchases AS purchase
         LEFT JOIN LATERAL (
             SELECT sum(amount) AS amount FROM dark_matter_ledger AS entry
             WHERE entry.user_id = purchase.user_id
               AND entry.kind IN ('shop', 'gift_sent')
               AND entry.reference = purchase.id::TEXT) AS taken ON TRUE
         WHERE taken.amount IS DISTINCT FROM -purchase.price",
    ),
    (
        "the shop took another amount than its purchases cost",
        "SELECT bought.user_id, bought.price, taken.amount FROM (
             SELECT user_id, sum(price) AS price FROM premium_purchases GROUP BY user_id) AS bought
         FULL JOIN (
             SELECT user_id, -sum(amount) AS amount FROM dark_matter_ledger
             WHERE kind IN ('shop', 'gift_sent') GROUP BY user_id) AS taken USING (user_id)
         WHERE bought.price IS DISTINCT FROM taken.amount",
    ),
    (
        "a paid order gave another amount than its pack",
        "SELECT id, status, dark_matter, credited FROM payment_orders
         WHERE credited NOT IN (0, dark_matter) OR (status = 'paid' AND credited <> dark_matter)
            OR (status IN ('refunded', 'cancelled', 'created', 'failed') AND credited <> 0)",
    ),
    (
        "bought Dark Matter differs from the orders",
        "SELECT orders.user_id, orders.credited, given.amount FROM (
             SELECT user_id, sum(credited) AS credited FROM payment_orders GROUP BY user_id
         ) AS orders
         LEFT JOIN (SELECT user_id, sum(amount) AS amount FROM dark_matter_ledger
                    WHERE kind LIKE 'purchase%' GROUP BY user_id) AS given USING (user_id)
         WHERE orders.credited <> COALESCE(given.amount, 0)",
    ),
];

/// Production by the rules in the specification, calculated here again. More
/// than the rules allow is a fault; less can only come from a full store.
/// `boost` is what officers and boosters may add at most.
const PRODUCTION: &str = "
    WITH facts AS (
        SELECT *, EXTRACT(EPOCH FROM to_time - from_time) / 3600.0 AS hours,
               GREATEST(floor((temperature + 160) / 6.0), 0) * satellites
               + 20 * levels[4] * 1.1 ^ levels[4]
               + 30 * levels[5] * (1.05 + 0.01 * energy_technology) ^ levels[5] AS energy,
               10 * levels[1] * 1.1 ^ levels[1] + 10 * levels[2] * 1.1 ^ levels[2]
               + 20 * levels[3] * 1.1 ^ levels[3] AS need
        FROM load_ledger.production
    ), mines AS (
        SELECT *, CASE WHEN need > 0 THEN LEAST(energy / need, 1) ELSE 1 END AS share FROM facts
    ), expected AS (
        SELECT *, ARRAY[
            {speed} * hours * (30 + 30 * levels[1] * 1.1 ^ levels[1] * share),
            {speed} * hours * (15 + 20 * levels[2] * 1.1 ^ levels[2] * share),
            {speed} * hours * 10 * levels[3] * 1.1 ^ levels[3]
                * (1.28 - 0.002 * temperature) * share] AS made
        FROM mines
    )
    SELECT planet_id, tx, hours, levels, satellites, temperature, energy_technology, place,
           made[place] AS expected, after[place] - before[place] AS found
    FROM expected CROSS JOIN generate_series(1, 3) AS place
    WHERE after[place] - before[place] > made[place] * {boost} * 1.001 + 2";

/// Faults put in on purpose, each with the kind under which it has to be found.
const PLANTED: &[(&str, &str)] = &[
    (
        "resources without an explanation",
        "UPDATE planets SET metal = metal + 1 WHERE id = (SELECT min(id) FROM planets)",
    ),
    (
        "units without an explanation",
        "UPDATE planets SET small_cargo = small_cargo + 1
         WHERE id = (SELECT min(id) FROM planets)",
    ),
    (
        "stock differs from the books",
        "SET session_replication_role = replica;
         UPDATE planets SET crystal = crystal + 1 WHERE id = (SELECT min(id) FROM planets);
         SET session_replication_role = origin",
    ),
    (
        "units differ from the books",
        "SET session_replication_role = replica;
         UPDATE planets SET cruiser = cruiser + 1 WHERE id = (SELECT min(id) FROM planets);
         SET session_replication_role = origin",
    ),
    (
        "a wallet differs from its history",
        // The game refuses it otherwise.
        "SET session_replication_role = replica;
         UPDATE users SET dark_matter = dark_matter + 1
         WHERE id = (SELECT min(user_id) FROM dark_matter_ledger);
         SET session_replication_role = origin",
    ),
    (
        "the shop took another amount than its purchases cost",
        "UPDATE premium_purchases SET price = price + 1
         WHERE id = (SELECT min(id) FROM premium_purchases)",
    ),
    (
        "more production than the rules give",
        "UPDATE planets SET metal = metal + 10000000, last_resource_update = now() + INTERVAL '1 s'
         WHERE id = (SELECT max(id) FROM planets)",
    ),
    (
        "below zero",
        "INSERT INTO load_ledger.below_zero (place, id, contents) VALUES ('planet', 1, '[-1]')",
    ),
    (
        "confirmed and not there",
        "SET session_replication_role = replica;
         DELETE FROM messages WHERE command_id LIKE 'load-%';
         SET session_replication_role = origin",
    ),
];

/// Shows that the check can fail. For a database that is thrown away after it.
pub async fn prove(owner: &Client, game: &Game, universe_speed: i32) -> Result<(), String> {
    // Change only specialist columns so that a missing UPDATE trigger guard
    // cannot be hidden by another ship changing in the same statement.
    owner
        .batch_execute(
            "BEGIN;
             UPDATE planets SET salvager = salvager + 1 WHERE id = (SELECT min(id) FROM planets);
             UPDATE planets SET surveyor = surveyor + 1 WHERE id = (SELECT min(id) FROM planets);
             UPDATE planets SET excavator = excavator + 1 WHERE id = (SELECT min(id) FROM planets);
             UPDATE moons SET salvager = salvager + 1
                 WHERE id = (SELECT min(id) FROM moons WHERE destroyed_at IS NULL);
             UPDATE moons SET surveyor = surveyor + 1
                 WHERE id = (SELECT min(id) FROM moons WHERE destroyed_at IS NULL);
             DO $$ BEGIN
                 IF (SELECT count(*) FROM load_ledger.units
                     WHERE tx = pg_current_xact_id()::text::bigint AND amount = 1
                     AND unit IN ('salvager', 'surveyor', 'excavator'))
                     <> 3 + (CASE WHEN EXISTS (SELECT FROM moons WHERE destroyed_at IS NULL)
                                 THEN 2 ELSE 0 END) THEN
                     RAISE EXCEPTION 'missing specialist ship ledger entry';
                 END IF;
             END $$;
             ROLLBACK;",
        )
        .await
        .map_err(|error| format!("specialist ship check: {error:?}"))?;
    for (kind, fault) in PLANTED {
        owner
            .batch_execute(fault)
            .await
            .map_err(|error| format!("planting \"{kind}\": {error:?}"))?;
    }
    let (faults, _) = check(owner, game, universe_speed).await?;
    let missed: Vec<_> = PLANTED
        .iter()
        .map(|(kind, _)| *kind)
        .filter(|kind| !faults.contains_key(*kind))
        .collect();
    if missed.is_empty() {
        println!("all {} planted faults were found", PLANTED.len());
        Ok(())
    } else {
        Err(format!("planted faults that were not found: {missed:?}"))
    }
}

/// What the answers promised has to be in the database.
async fn broken_promises(owner: &Client, game: &Game) -> Result<Vec<String>, String> {
    let mut wanted = BTreeMap::<&str, Vec<(i32, String, i64)>>::new();
    for promise in game.promises.lock().unwrap().iter() {
        let user = if promise.what == "/data/listing/id" {
            0
        } else {
            promise.user_id
        };
        wanted
            .entry(promise.what)
            .or_default()
            .push((user, promise.command.clone(), promise.id));
    }
    let mut broken = Vec::new();
    for (what, promises) in wanted {
        let exists = match what {
            "/data/fleet/fleetId" => "FROM fleets AS t WHERE t.id = p.id AND t.user_id = p.person",
            "/data/listing/id" => "FROM market_listings AS t WHERE t.id = p.id",
            "/data/purchaseId" => {
                "FROM premium_purchases AS t WHERE t.id = p.id AND t.user_id = p.person
                 AND t.command_id = p.command"
            }
            "/data/order/id" => {
                "FROM payment_orders AS t WHERE t.id = p.id AND t.user_id = p.person
                 AND t.command_id = p.command"
            }
            "/data/messageId" => {
                "FROM messages AS t WHERE t.id = p.id AND t.from_user_id = p.person
                 AND t.command_id = p.command"
            }
            "/data/line/id" => {
                "FROM chat_messages AS t WHERE t.id = p.id AND t.user_id = p.person
                 AND t.command_id = p.command"
            }
            "/data/attack/attackId" => {
                "FROM missile_attacks AS t WHERE t.id = p.id AND t.attacker_id = p.person
                 AND t.command_id = p.command"
            }
            // Finished orders are removed; the answer stays with the key.
            _ => {
                "FROM gameplay_commands AS t WHERE t.user_id = p.person
                 AND t.command_id = p.command
                 AND COALESCE(t.answer ->> 'queueId', t.answer ->> 'orderId') = p.id::TEXT"
            }
        };
        let people: Vec<i32> = promises.iter().map(|promise| promise.0).collect();
        let commands: Vec<&str> = promises.iter().map(|promise| promise.1.as_str()).collect();
        let ids: Vec<i64> = promises.iter().map(|promise| promise.2).collect();
        let sql = format!(
            "SELECT p.person, p.command, p.id
             FROM unnest($1::INTEGER[], $2::TEXT[], $3::BIGINT[]) AS p (person, command, id)
             WHERE NOT EXISTS (SELECT 1 {exists})"
        );
        let missing = owner
            .query(&sql, &[&people, &commands, &ids])
            .await
            .map_err(|error| format!("{what}: {error}"))?;
        broken.extend(missing.iter().map(|row| {
            format!(
                "{what}: {} of player {} was confirmed as {} and is not there",
                row.get::<_, String>(1),
                row.get::<_, i32>(0),
                row.get::<_, i64>(2)
            )
        }));
    }
    Ok(broken)
}

/// Every fault, by kind. Empty kinds are left out, so an empty map is a proof.
pub async fn check(
    owner: &Client,
    game: &Game,
    universe_speed: i32,
) -> Result<(BTreeMap<String, Vec<Value>>, Value), String> {
    let failed = |error: tokio_postgres::Error| {
        error
            .as_db_error()
            .map_or_else(|| error.to_string(), |error| error.message().to_string())
    };
    let mut faults = BTreeMap::<String, Vec<Value>>::new();
    let mut add = |name: &str, found: Vec<Value>| {
        if !found.is_empty() {
            faults.insert(name.to_string(), found);
        }
    };
    owner
        .batch_execute(
            "CREATE INDEX IF NOT EXISTS stock_tx ON load_ledger.stock (tx);
             CREATE INDEX IF NOT EXISTS units_tx ON load_ledger.units (tx);
             ANALYZE load_ledger.stock, load_ledger.units",
        )
        .await
        .map_err(failed)?;
    let resources = rows(owner, RESOURCES).await.map_err(failed)?;
    let (sunk, unexplained): (Vec<_>, Vec<_>) =
        resources.into_iter().partition(|row| row["sunk"] == true);
    add("resources without an explanation", unexplained);
    for (name, sql) in [
        ("units without an explanation", UNITS),
        ("stock differs from the books", INVENTORY),
        ("units differ from the books", UNIT_INVENTORY),
        // Who gets the money back after spending what it bought is in debt (PAY-011).
        // Nothing else may lead there, or deeper into it.
        (
            "below zero",
            "SELECT * FROM load_ledger.below_zero AS found
             WHERE place <> 'dark matter' OR NOT EXISTS (
                 SELECT 1 FROM load_ledger.dark_matter AS entry
                 WHERE entry.tx = found.tx AND entry.user_id = found.id
                   AND (entry.amount > 0 AND account IN ('purchase_refund', 'purchase_dispute')
                        OR entry.amount < 0 AND account <> 'player'))",
        ),
    ] {
        add(name, rows(owner, sql).await.map_err(failed)?);
    }
    for (name, sql) in DARK_MATTER {
        add(name, rows(owner, sql).await.map_err(failed)?);
    }
    // Bronze gives 25 per cent, officers and classes add to it.
    let sql = PRODUCTION
        .replace("{speed}", &universe_speed.to_string())
        .replace("{boost}", "1.5");
    add(
        "more production than the rules give",
        rows(owner, &sql).await.map_err(failed)?,
    );
    let texts = |list: Vec<String>| list.into_iter().map(Value::from).collect::<Vec<_>>();
    add(
        "confirmed and not there",
        texts(broken_promises(owner, game).await?),
    );
    add(
        "one key, two orders",
        texts(game.contradictions.lock().unwrap().clone()),
    );
    add("two keys, one order", texts(game.one_order_for_two_keys()));
    let totals = rows(
        owner,
        "SELECT account, count(*) AS entries, sum(metal) AS metal, sum(crystal) AS crystal,
                sum(deuterium) AS deuterium FROM load_ledger.stock GROUP BY account ORDER BY account",
    )
    .await
    .map_err(failed)?;
    let units = rows(
        owner,
        "SELECT account, count(*) AS entries, sum(amount) AS units
         FROM load_ledger.units GROUP BY account ORDER BY account",
    )
    .await
    .map_err(failed)?;
    let dark_matter = rows(
        owner,
        "SELECT account, count(*) AS entries, sum(amount) AS amount
         FROM load_ledger.dark_matter GROUP BY account ORDER BY account",
    )
    .await
    .map_err(failed)?;
    // Keep an independent coverage count, including losses after combat.
    // A clean run with no such attempts cannot exercise the moon ledger.
    let moon_attempts = rows(
        owner,
        "SELECT count(*) AS attempts,
                count(*) FILTER (WHERE (moon_destruction->>'deathstarsLost')::bigint > 0) AS losses,
                count(*) FILTER (WHERE (moon_destruction->>'fleetDestroyed')::boolean
                    AND loot_metal + loot_crystal + loot_deuterium > 0) AS lost_loot
         FROM combat_reports WHERE moon_destruction IS NOT NULL AND moon_destruction <> 'null'::jsonb",
    )
    .await
    .map_err(failed)?;
    let summary = json!({
        "moonDestruction": moon_attempts.first(),
        "resources": totals, "units": units, "darkMatter": dark_matter,
        "battlesThatSankCargo": sunk.len(),
        "confirmedOrders": game.promises.lock().unwrap().len(),
    });
    Ok((faults, summary))
}
