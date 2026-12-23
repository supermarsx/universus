//! The one place that decides how a database is reached.

use deadpool_postgres::{Manager, ManagerConfig, RecyclingMethod};
use tokio_postgres::{Config, NoTls};

use crate::DbResult;

/// How requests to cancel a query reach the server: like the connections do.
pub(crate) fn tls(database_url: &str) -> DbResult<Option<platform_tls::PostgresTls>> {
    Ok(platform_tls::postgres(database_url)?.tls)
}

/// Reads an address, TLS settings included (see `platform_tls`), and lets the
/// caller set limits. Errors never hold the address.
pub(crate) fn manager(database_url: &str, adjust: impl FnOnce(&mut Config)) -> DbResult<Manager> {
    let mut target = platform_tls::postgres(database_url)?;
    adjust(&mut target.config);
    let settings = ManagerConfig {
        recycling_method: RecyclingMethod::Fast,
    };
    Ok(match target.tls {
        None => Manager::from_config(target.config, NoTls, settings),
        Some(tls) => Manager::from_config(target.config, tls, settings),
    })
}
