//! The one place that decides how a database is reached.

use std::future::Future;
use std::pin::Pin;
use std::time::Instant;

use deadpool_postgres::{ConfigConnectImpl, Connect, Manager, ManagerConfig, RecyclingMethod};
use tokio::task::JoinHandle;
use tokio_postgres::{Config, Error, NoTls};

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
        None => {
            let connect = Told(ConfigConnectImpl { tls: NoTls });
            Manager::from_connect(target.config, connect, settings)
        }
        Some(tls) => {
            let connect = Told(ConfigConnectImpl { tls });
            Manager::from_connect(target.config, connect, settings)
        }
    })
}

/// Writes down why a connection could not be made. The text of the error says
/// only that it could not, and most callers pass on no more than that text.
struct Told<C>(C);

type Connection = Result<(tokio_postgres::Client, JoinHandle<()>), Error>;

impl<C: Connect> Connect for Told<C> {
    fn connect(&self, target: &Config) -> Pin<Box<dyn Future<Output = Connection> + Send + '_>> {
        let work = self.0.connect(target);
        Box::pin(async move {
            let start = Instant::now();
            let made = work.await;
            if let Err(error) = &made {
                let reason = std::error::Error::source(error)
                    .map_or_else(String::new, |source| source.to_string());
                let milliseconds = start.elapsed().as_millis();
                if tracing::dispatcher::has_been_set() {
                    tracing::warn!(%error, reason, milliseconds, "no connection to the database");
                } else {
                    // A test or a tool without a log.
                    eprintln!(
                        "no connection to the database after {milliseconds} ms: {error}: {reason}"
                    );
                }
            }
            made
        })
    }
}
