//! What the statements of the daily deletion cost on a universe with months of
//! history, without the indexes of step 289 and with them. Nothing is changed:
//! every measurement is rolled back.

use serde_json::{json, Value};
use tokio_postgres::Client;

/// The indexes whose worth is in question, by the step that adds them.
const NEW_INDEXES: &[&str] = &["idx_market_listings_ended", "idx_player_activity_log_time"];

struct Cost {
    milliseconds: f64,
    blocks: i64,
    rows: i64,
    /// Whole tables and sorts, which grow with the table and not with the batch.
    grows: Vec<String>,
}

fn walk(node: &Value, table: &str, grows: &mut Vec<String>) {
    let kind = node["Node Type"].as_str().unwrap_or_default();
    let is_this = node["Relation Name"] == table;
    if (kind == "Seq Scan" && is_this) || kind == "Sort" {
        let rows = node["Actual Rows"].as_f64().unwrap_or_default();
        let removed = node["Rows Removed by Filter"].as_f64().unwrap_or_default();
        if rows + removed > 100.0 {
            grows.push(format!("{kind} of {} rows", rows + removed));
        }
    }
    for child in node["Plans"].as_array().into_iter().flatten() {
        walk(child, table, grows);
    }
}

async fn cost(
    client: &mut Client,
    drops: &[&str],
    table: &str,
    sql: &str,
) -> Result<Cost, tokio_postgres::Error> {
    let transaction = client.transaction().await?;
    for index in drops {
        transaction
            .batch_execute(&format!("DROP INDEX IF EXISTS {index}"))
            .await?;
    }
    // As the deletion sets it.
    transaction
        .batch_execute("SET LOCAL enable_sort = off; SET LOCAL app.retention = 'on'")
        .await?;
    let sql = format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {sql}");
    let plan: Value = transaction.query_one(&sql, &[]).await?.get(0);
    transaction.rollback().await?;
    let plan = &plan[0];
    let top = &plan["Plan"];
    let mut grows = Vec::new();
    walk(top, table, &mut grows);
    // The batch is the only child that says how many rows were found.
    fn found(node: &Value) -> i64 {
        if node["Node Type"] == "Limit" {
            return node["Actual Rows"].as_f64().unwrap_or_default() as i64;
        }
        let children = node["Plans"].as_array().into_iter().flatten();
        children.map(found).max().unwrap_or_default()
    }
    Ok(Cost {
        milliseconds: plan["Execution Time"].as_f64().unwrap_or_default(),
        blocks: top["Shared Hit Blocks"].as_i64().unwrap_or_default()
            + top["Shared Read Blocks"].as_i64().unwrap_or_default(),
        rows: found(top),
        grows,
    })
}

/// Batches of the first size that the deletion uses.
pub async fn deletion(client: &mut Client) -> Value {
    let mut found = Vec::new();
    for rule in platform_db::retention_rules() {
        // These go through functions of the database.
        let sql = rule.remove_sql().replace("$1", "200");
        let size = format!("SELECT count(*) FROM {}", rule.table);
        let size: i64 = match client.query_one(&size, &[]).await {
            Ok(row) => row.get(0),
            Err(_) => continue,
        };
        if size < 1_000 {
            continue;
        }
        let mut line = json!({ "table": rule.table, "rows": size });
        // Twice, so that both find their pages in memory.
        for (name, drops) in [
            ("warm", NEW_INDEXES),
            ("before", NEW_INDEXES),
            ("after", &[]),
        ] {
            line[name] = match cost(client, drops, rule.table, &sql).await {
                Ok(cost) => json!({
                    "milliseconds": cost.milliseconds, "blocks": cost.blocks,
                    "deleted": cost.rows, "grows": cost.grows,
                }),
                Err(error) => json!({ "error": error.as_db_error().map(|e| e.message()) }),
            };
        }
        line["warm"].take();
        println!("{line}");
        found.push(line);
    }
    found.into()
}
