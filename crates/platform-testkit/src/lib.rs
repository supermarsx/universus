//! Disposable PostgreSQL for tests.
//!
//! ```text
//! let db = platform_testkit::TestDatabase::create().await;
//! let client = db.client().await;      // raw SQL
//! let database = db.database();        // platform_db::Database, call again for a "restart"
//! ```
//!
//! Safety rules, all enforced here and proved in `tests/safety_postgres.rs`:
//!
//! * No caller can supply a host, port or URL. Servers are containers started by
//!   this crate, either by this process or by the `pg-harness` runner.
//! * A server is used only if its address is loopback, it reports
//!   `universus.disposable = on`, and it reports the random token given to the
//!   container when it was created.
//! * A database is removed only if this process created it and the token stored
//!   in its comment still matches.
//! * If Docker or PostgreSQL is unavailable the test fails. It never skips.
//!
//! A container lives exactly as long as the process that started it: it holds
//! the other end of a pipe and exits when that pipe closes, however the process
//! ended. Its data is on tmpfs, so no volume is left behind.

mod database;
mod docker;
pub mod migrations;
mod nesting;
mod numbers;
mod program;
mod redis;
pub mod report;
mod server;
mod sign_up;

pub use database::{grant_staff_role, TestDatabase};
pub use nesting::hidden_nesting;
pub use program::{free_port, listening, request_text, Held, Program, StoppingServer, Upstream};
pub use redis::TestRedis;
pub use server::{TestServer, CONTAINER_ENV};
pub use sign_up::{sign_up_body, solve_challenge, solving_challenges, verify_address};

pub(crate) type Result<T> = std::result::Result<T, String>;

pub(crate) fn random_token() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// Run a future to completion on its own thread and runtime. Usable from inside
/// another runtime and from `Drop`.
pub(crate) fn run_isolated<T, F>(future: F) -> T
where
    T: Send,
    F: std::future::Future<Output = T> + Send,
{
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("testkit runtime")
                    .block_on(future)
            })
            .join()
            .expect("testkit worker thread")
    })
}
