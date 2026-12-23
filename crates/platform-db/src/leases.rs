//! Leases for work that only one process may do at a time (SHD-013).
//!
//! A lease has a number that rises whenever it changes hands. Whoever writes
//! under a lease calls [`require_lease`] in the same transaction: a process
//! that was replaced, for example because it stood still for a minute, is then
//! refused, whatever it still believes.

use std::time::Duration;

use tokio_postgres::GenericClient;

use crate::{Database, DbResult};

/// SQLSTATE of a write under a lease that has a new holder.
pub const LEASE_LOST: &str = "UV010";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub name: String,
    pub fence: i64,
}

/// A name for this process that no other one has, also after a restart.
pub fn process_instance(service: &str) -> String {
    static INSTANCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let instance = INSTANCE.get_or_init(|| {
        use rand::RngCore;
        let mut bytes = [0_u8; 6];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    });
    format!("{service}-{instance}")
}

fn seconds(duration: Duration) -> i32 {
    i32::try_from(duration.as_secs().max(1)).unwrap_or(i32::MAX)
}

impl Database {
    /// `None` while somebody else holds it.
    pub async fn acquire_lease(
        &self,
        name: &str,
        holder: &str,
        time: Duration,
    ) -> DbResult<Option<Lease>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let fence: Option<i64> = client
            .query_one(
                "SELECT lease_acquire($1, $2, $3) AS fence",
                &[&name, &holder, &seconds(time)],
            )
            .await
            .map_err(|error| error.to_string())?
            .get("fence");
        Ok(fence.map(|fence| Lease {
            name: name.to_string(),
            fence,
        }))
    }

    /// `false` if it has a new holder.
    pub async fn renew_lease(&self, lease: &Lease, time: Duration) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        Ok(client
            .query_one(
                "SELECT lease_renew($1, $2, $3) AS held",
                &[&lease.name, &lease.fence, &seconds(time)],
            )
            .await
            .map_err(|error| error.to_string())?
            .get("held"))
    }

    pub async fn release_lease(&self, lease: &Lease) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute("SELECT lease_release($1, $2)", &[&lease.name, &lease.fence])
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Says that this copy of a service works on this shard, and forgets copies
    /// that have been silent for a day.
    pub async fn worker_seen(&self, service: &str, instance: &str) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "WITH silent AS (
                    DELETE FROM worker_heartbeats
                    WHERE seen_at < now() - INTERVAL '1 day' AND instance <> $2
                 )
                 INSERT INTO worker_heartbeats (service, instance) VALUES ($1, $2)
                 ON CONFLICT (service, instance) DO UPDATE SET seen_at = now()",
                &[&service, &instance],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

/// Fails with [`LEASE_LOST`] if the lease has a new holder. Otherwise nobody
/// takes it over before the transaction ends.
pub async fn require_lease(
    transaction: &impl GenericClient,
    lease: &Lease,
) -> Result<(), tokio_postgres::Error> {
    transaction
        .execute("SELECT lease_require($1, $2)", &[&lease.name, &lease.fence])
        .await
        .map(|_| ())
}
