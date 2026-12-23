//! Copying the rows of a universe into another database, and telling whether
//! two copies are the same.
//!
//! The copy grows in a schema of its own on the target, where no service looks.
//! Every table is compared in parts, by a checksum of its rows, and only parts
//! that differ are copied again. So the same step does the first copy, catches
//! up with what changed, and goes on after a crash.

use futures_util::{pin_mut, SinkExt, StreamExt};
use tokio_postgres::{Client, CopyOutStream, GenericClient, Transaction};

use super::MoveError;

/// Tables are compared in this many parts.
const PARTS: i32 = 256;

/// The text of a row must not depend on the settings of a connection.
pub(super) const SAME_TEXT: &str = "SET TIME ZONE 'UTC'; SET DateStyle = 'ISO, YMD';
    SET IntervalStyle = 'postgres'; SET bytea_output = 'hex'; SET extra_float_digits = 1;
    SET search_path = public, pg_temp; SET statement_timeout = 0;";

/// A connection, or a transaction on it, that rows are read from.
pub(super) trait RowSource: GenericClient {
    async fn copy_rows(&self, sql: &str) -> Result<CopyOutStream, tokio_postgres::Error>;
}

impl RowSource for Client {
    async fn copy_rows(&self, sql: &str) -> Result<CopyOutStream, tokio_postgres::Error> {
        self.copy_out(sql).await
    }
}

impl RowSource for Transaction<'_> {
    async fn copy_rows(&self, sql: &str) -> Result<CopyOutStream, tokio_postgres::Error> {
        self.copy_out(sql).await
    }
}

#[derive(Debug, Clone)]
pub(super) struct MovedTable {
    pub name: String,
    /// Every column that is stored, quoted, by name.
    columns: String,
    key: String,
    /// Which rows belong to the universe.
    pub condition: String,
    /// Rows stay behind as well, and those that the target has already are kept.
    pub shared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sum {
    pub rows: i64,
    pub checksum: String,
}

struct Part {
    part: i32,
    rows: i64,
    checksum: i128,
}

/// What a universe consists of; rows that others need come first.
pub(super) async fn moved_tables(
    client: &impl GenericClient,
    universes: &[i64],
) -> Result<Vec<MovedTable>, MoveError> {
    let ids = universes
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let ids = format!("'{{{ids}}}'::BIGINT[]");
    let rows = client
        .query(
            "SELECT rule.table_name, rule.kind = 'shared' AS shared,
                    COALESCE(rule.condition, 'TRUE') AS condition,
                    (SELECT string_agg(quote_ident(attname), ', ' ORDER BY attname)
                     FROM pg_attribute
                     WHERE attrelid = class.oid AND attnum > 0 AND NOT attisdropped
                       AND attgenerated = '') AS columns,
                    (SELECT string_agg(quote_ident(attname), ', ' ORDER BY attname)
                     FROM pg_index
                     JOIN pg_attribute ON attrelid = indrelid AND attnum = ANY (indkey)
                     WHERE indrelid = class.oid AND indisprimary) AS key
             FROM universe_move_rules() AS rule
             JOIN pg_class AS class ON class.relname = rule.table_name
                  AND class.relnamespace = 'public'::REGNAMESPACE
             WHERE rule.kind IN ('universe', 'shared')
             ORDER BY rule.place NULLS LAST, rule.table_name",
            &[],
        )
        .await?;
    rows.iter()
        .map(|row| {
            let name: String = row.get("table_name");
            Ok(MovedTable {
                columns: row.get("columns"),
                key: row.get::<_, Option<String>>("key").ok_or_else(|| {
                    MoveError::Refused(format!("the table {name} has no primary key"))
                })?,
                condition: row.get::<_, String>("condition").replace("$1", &ids),
                shared: row.get("shared"),
                name,
            })
        })
        .collect()
}

impl MovedTable {
    /// The rows of the universe in the game tables.
    pub fn here(&self) -> String {
        format!("public.{} WHERE ({})", self.name, self.condition)
    }

    pub fn copied(&self, schema: &str) -> String {
        format!("{schema}.{} WHERE TRUE", self.name)
    }

    /// The rows in the game tables that came from the copy. The shard may have
    /// had others that belong to the universe, for example what its staff did
    /// here as visitors.
    pub fn arrived(&self, schema: &str) -> String {
        format!(
            "public.{name} WHERE ({key}) IN (SELECT {key} FROM {schema}.{name})",
            name = self.name,
            key = self.key
        )
    }

    pub fn rows(&self) -> String {
        format!("SELECT * FROM {}", self.here())
    }

    /// Those that belong to no universe or to another one.
    pub fn other_rows(&self) -> String {
        format!(
            "SELECT * FROM public.{} WHERE ({}) IS NOT TRUE",
            self.name, self.condition
        )
    }

    fn part_of_row(&self) -> String {
        format!(
            "(hashtextextended(ROW({})::TEXT, 0) & {})::INTEGER",
            self.key,
            PARTS - 1
        )
    }

    async fn parts(&self, client: &impl GenericClient, from: &str) -> Result<Vec<Part>, MoveError> {
        client
            .query(
                &format!(
                    "SELECT {} AS part, COUNT(*) AS rows,
                            SUM(hashtextextended(ROW({})::TEXT, 0))::TEXT AS checksum
                     FROM {from} GROUP BY 1 ORDER BY 1",
                    self.part_of_row(),
                    self.columns
                ),
                &[],
            )
            .await?
            .iter()
            .map(|row| {
                let checksum: String = row.get("checksum");
                Ok(Part {
                    part: row.get("part"),
                    rows: row.get("rows"),
                    checksum: checksum
                        .parse()
                        .map_err(|_| MoveError::Database(format!("{checksum} is no checksum")))?,
                })
            })
            .collect()
    }

    /// Number and checksum of rows, which do not depend on their order.
    pub async fn sum(&self, client: &impl GenericClient, from: &str) -> Result<Sum, MoveError> {
        Ok(total(&self.parts(client, from).await?))
    }

    pub async fn create_copy(
        &self,
        target: &impl GenericClient,
        schema: &str,
    ) -> Result<(), MoveError> {
        target
            .execute("SELECT shard_copy_table($1, $2)", &[&schema, &self.name])
            .await?;
        Ok(())
    }

    /// Makes the copy equal to the source as it was a moment ago. Returns how
    /// many rows were copied, and what the copy has now.
    pub async fn follow(
        &self,
        source: &impl RowSource,
        target: &mut Client,
        schema: &str,
    ) -> Result<(i64, Sum), MoveError> {
        let (here, there) = (self.here(), self.copied(schema));
        let (wanted, present) =
            tokio::try_join!(self.parts(source, &here), self.parts(&*target, &there))?;
        let same = |part: &Part, others: &[Part]| {
            others
                .binary_search_by_key(&part.part, |other| other.part)
                .is_ok_and(|at| {
                    (others[at].rows, others[at].checksum) == (part.rows, part.checksum)
                })
        };
        let mut stale: Vec<i32> = wanted
            .iter()
            .filter(|part| !same(part, &present))
            .chain(present.iter().filter(|part| !same(part, &wanted)))
            .map(|part| part.part)
            .collect();
        stale.sort_unstable();
        stale.dedup();
        if stale.is_empty() {
            return Ok((0, total(&wanted)));
        }
        let parts = format!(
            "{} = ANY ('{{{}}}'::INTEGER[])",
            self.part_of_row(),
            stale
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
        let transaction = target.transaction().await?;
        if !present.is_empty() {
            transaction
                .execute(&format!("DELETE FROM {there} AND {parts}"), &[])
                .await?;
        }
        let copied = self
            .stream(source, &transaction, schema, &format!("{here} AND {parts}"))
            .await?;
        transaction.commit().await?;
        Ok((copied as i64, total(&wanted)))
    }

    async fn stream(
        &self,
        source: &impl RowSource,
        target: &Transaction<'_>,
        schema: &str,
        from: &str,
    ) -> Result<u64, MoveError> {
        let rows = source
            .copy_rows(&format!(
                "COPY (SELECT {} FROM {from}) TO STDOUT (FORMAT binary)",
                self.columns
            ))
            .await?;
        let copy = target
            .copy_in(&format!(
                "COPY {schema}.{} ({}) FROM STDIN (FORMAT binary)",
                self.name, self.columns
            ))
            .await?;
        pin_mut!(rows, copy);
        while let Some(bytes) = rows.next().await {
            copy.send(bytes?).await?;
        }
        Ok(copy.finish().await?)
    }

    /// Keeps others from changing these rows, and from adding rows that belong to
    /// them, until the transaction ends. Returns how many there are.
    pub async fn lock(&self, source: &Transaction<'_>) -> Result<i64, MoveError> {
        Ok(source
            .query_one(
                &format!(
                    "SELECT COUNT(*) FROM (SELECT 1 FROM {} FOR UPDATE) AS locked",
                    self.here()
                ),
                &[],
            )
            .await?
            .get(0))
    }

    pub async fn insert_from_copy(
        &self,
        target: &Transaction<'_>,
        schema: &str,
    ) -> Result<u64, MoveError> {
        let columns = &self.columns;
        Ok(target
            .execute(
                &format!(
                    "INSERT INTO public.{name} ({columns}) OVERRIDING SYSTEM VALUE
                     SELECT {columns} FROM {schema}.{name}{}",
                    if self.shared {
                        " ON CONFLICT DO NOTHING"
                    } else {
                        ""
                    },
                    name = self.name,
                ),
                &[],
            )
            .await?)
    }

    pub async fn delete(&self, source: &Transaction<'_>) -> Result<u64, MoveError> {
        Ok(source
            .execute(&format!("DELETE FROM {}", self.here()), &[])
            .await?)
    }
}

fn total(parts: &[Part]) -> Sum {
    // Each part is far below the limit of this type.
    let checksum: i128 = parts.iter().map(|part| part.checksum).sum();
    Sum {
        rows: parts.iter().map(|part| part.rows).sum(),
        checksum: format!("{:016x}", checksum as u64),
    }
}
