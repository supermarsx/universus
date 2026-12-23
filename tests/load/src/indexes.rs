//! The statements that cost most, their plans, and what the indexes are good for.

use serde_json::{json, Value};
use tokio_postgres::Client;

const DEAREST: &str = "
    SELECT query, calls, total_exec_time, mean_exec_time, max_exec_time, rows,
           shared_blks_hit + shared_blks_read AS blocks
    FROM pg_stat_statements
    WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
      AND query NOT ILIKE '%load_ledger%' AND query NOT ILIKE '%pg_stat%'
      AND query !~* '^\\s*(begin|commit|rollback|set|create|alter|analyze|explain)'";

/// Tables that are read from end to end although they are not small.
const WHOLE_TABLES: &str = "
    SELECT relname AS table, seq_scan AS scans, seq_tup_read AS rows_read, idx_scan AS index_scans,
           n_live_tup AS rows
    FROM pg_stat_user_tables
    WHERE schemaname = 'public' AND seq_scan > 0 AND n_live_tup > 1000
    ORDER BY seq_tup_read DESC LIMIT 25";

const UNUSED: &str = "
    SELECT relname AS table, indexrelname AS index, pg_relation_size(stats.indexrelid) / 1024 AS kib
    FROM pg_stat_user_indexes AS stats JOIN pg_index USING (indexrelid)
    WHERE schemaname = 'public' AND idx_scan = 0 AND NOT indisunique AND NOT indisexclusion
    ORDER BY pg_relation_size(stats.indexrelid) DESC, indexrelname";

/// Foreign keys whose columns are not the first ones of any complete index.
const BARE_FOREIGN_KEYS: &str = "
    SELECT conrelid::regclass::TEXT AS table, conname AS key,
           confrelid::regclass::TEXT AS target, confdeltype AS on_delete,
           (SELECT array_agg(attname::TEXT) FROM pg_attribute
            WHERE attrelid = conrelid AND attnum = ANY (conkey)) AS columns,
           (SELECT n_live_tup FROM pg_stat_user_tables WHERE relid = conrelid) AS rows
    FROM pg_constraint
    WHERE contype = 'f' AND connamespace = 'public'::regnamespace AND NOT EXISTS (
        SELECT 1 FROM pg_index
        WHERE indrelid = conrelid
          AND (indpred IS NULL OR pg_get_expr(indpred, indrelid) LIKE '%IS NOT NULL%')
          AND (indkey::SMALLINT[])[0:cardinality(conkey) - 1] @> conkey)
    ORDER BY rows DESC NULLS LAST, 1, 2";

async fn list(client: &Client, sql: &str) -> Vec<Value> {
    let sql = format!("SELECT to_jsonb(found) FROM ({sql}) AS found");
    match client.query(&sql, &[]).await {
        Ok(rows) => rows.iter().map(|row| row.get(0)).collect(),
        Err(error) => vec![json!({ "error": format!("{error:?}") })],
    }
}

/// The plan for unknown values, as for a prepared statement.
async fn plan(client: &Client, query: &str) -> Value {
    let sql = format!("EXPLAIN (GENERIC_PLAN) {query}");
    match client.simple_query(&sql).await {
        Ok(rows) => rows
            .iter()
            .filter_map(|row| match row {
                tokio_postgres::SimpleQueryMessage::Row(row) => row.get(0).map(Value::from),
                _ => None,
            })
            .collect(),
        Err(_) => Value::Null,
    }
}

pub async fn report(client: &Client) -> Value {
    let mut statements = Vec::new();
    for order in ["total_exec_time", "mean_exec_time"] {
        let least = if order == "mean_exec_time" {
            "AND calls > 20"
        } else {
            ""
        };
        let sql = format!("{DEAREST} {least} ORDER BY {order} DESC LIMIT 30");
        for mut statement in list(client, &sql).await {
            let query = statement["query"].as_str().unwrap_or_default().to_string();
            if statements
                .iter()
                .any(|known: &Value| known["query"] == query.as_str())
            {
                continue;
            }
            statement["plan"] = plan(client, &query).await;
            statements.push(statement);
        }
    }
    json!({
        "statements": statements,
        "wholeTables": list(client, WHOLE_TABLES).await,
        "unusedIndexes": list(client, UNUSED).await,
        "foreignKeysWithoutIndex": list(client, BARE_FOREIGN_KEYS).await,
    })
}
