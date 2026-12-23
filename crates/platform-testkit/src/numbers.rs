//! Equal numbers on two shards.

use crate::TestDatabase;

impl TestDatabase {
    /// Lets the next rows here get the same numbers as the next rows there.
    ///
    /// Shards of one directory give out different numbers. Databases that ran by
    /// themselves before have the same ones, and nothing may mix them up. Call it
    /// after the shards have started.
    pub async fn number_like(&self, other: &TestDatabase) {
        let counters = other
            .client()
            .await
            .query("SELECT table_name, last FROM shard_id_counters()", &[])
            .await
            .expect("counters of the other database");
        let client = self.client().await;
        for counter in counters {
            let (table, last): (String, i64) = (counter.get(0), counter.get(1));
            client
                .execute(
                    "SELECT setval(pg_get_serial_sequence($1, 'id'),
                                   GREATEST($2::BIGINT, 1), $2::BIGINT > 0)",
                    &[&table, &last],
                )
                .await
                .unwrap_or_else(|error| panic!("counter of {table}: {error}"));
        }
    }
}
