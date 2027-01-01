//! Statements that a connection keeps.
//!
//! `query("SELECT ...")` of `tokio_postgres` asks the server twice: to prepare the
//! statement, and to run it. Whoever imports [`Cached`] calls the methods below
//! instead, which have the same names and prepare a text once for each connection.
//! The work of the scheduler and the busiest requests are mostly such round trips.

use std::future::{poll_fn, Future};
use std::task::Poll;

pub(crate) use deadpool_postgres::{ClientWrapper as Client, Transaction};
use futures_util::future::maybe_done;
use tokio_postgres::error::SqlState;
use tokio_postgres::types::ToSql;
use tokio_postgres::{Error, Row, Statement};

/// Texts with numbers in them could fill the memory of the server otherwise.
const MOST_KEPT: usize = 600;

type Params<'a> = &'a [&'a (dyn ToSql + Sync)];

/// For a pooled client and its transactions. A trait method of the outer type
/// comes before the method of the type that it derefs to.
pub(crate) trait Cached {
    async fn kept(&self, sql: &str) -> Result<Statement, Error>;
    fn forget(&self, sql: &str);
    async fn query(&self, sql: &str, params: Params<'_>) -> Result<Vec<Row>, Error>;
    async fn query_one(&self, sql: &str, params: Params<'_>) -> Result<Row, Error>;
    async fn query_opt(&self, sql: &str, params: Params<'_>) -> Result<Option<Row>, Error>;
    async fn execute(&self, sql: &str, params: Params<'_>) -> Result<u64, Error>;
    /// Several questions in one round trip. The server takes them one after the
    /// other, each with a look of its own at the data, so one that follows a lock
    /// sees what was committed while the lock was waited for. After an error the
    /// rest of a transaction is not answered; the first error is returned.
    async fn query_together<const N: usize>(
        &self,
        questions: [(&str, Params<'_>); N],
    ) -> Result<[Vec<Row>; N], Error>;
}

/// A migration can change what a kept statement returns. It fails once then.
fn is_outdated(error: &Error) -> bool {
    error.code() == Some(&SqlState::FEATURE_NOT_SUPPORTED)
}

macro_rules! cached {
    ($type:ty, $inner:ty) => {
        impl Cached for $type {
            async fn kept(&self, sql: &str) -> Result<Statement, Error> {
                if self.statement_cache.size() >= MOST_KEPT {
                    self.statement_cache.clear();
                }
                self.prepare_cached(sql).await
            }

            fn forget(&self, sql: &str) {
                self.statement_cache.remove(sql, &[]);
            }

            async fn query(&self, sql: &str, params: Params<'_>) -> Result<Vec<Row>, Error> {
                let statement = self.kept(sql).await?;
                let answer = <$inner>::query(self, &statement, params).await;
                if answer.as_ref().is_err_and(is_outdated) {
                    self.forget(sql);
                }
                answer
            }

            async fn query_one(&self, sql: &str, params: Params<'_>) -> Result<Row, Error> {
                let statement = self.kept(sql).await?;
                let answer = <$inner>::query_one(self, &statement, params).await;
                if answer.as_ref().is_err_and(is_outdated) {
                    self.forget(sql);
                }
                answer
            }

            async fn query_opt(&self, sql: &str, params: Params<'_>) -> Result<Option<Row>, Error> {
                let statement = self.kept(sql).await?;
                let answer = <$inner>::query_opt(self, &statement, params).await;
                if answer.as_ref().is_err_and(is_outdated) {
                    self.forget(sql);
                }
                answer
            }

            async fn execute(&self, sql: &str, params: Params<'_>) -> Result<u64, Error> {
                let statement = self.kept(sql).await?;
                let answer = <$inner>::execute(self, &statement, params).await;
                if answer.as_ref().is_err_and(is_outdated) {
                    self.forget(sql);
                }
                answer
            }

            async fn query_together<const N: usize>(
                &self,
                questions: [(&str, Params<'_>); N],
            ) -> Result<[Vec<Row>; N], Error> {
                // Pipeline cache misses on this connection in one preparation
                // phase. Do not execute anything until every statement is ready,
                // or a cache hit could run before a lock earlier in the batch.
                let statements = futures_util::future::try_join_all(
                    questions.iter().map(|(sql, _)| self.kept(sql)),
                )
                .await?;
                let mut asked: Vec<_> = statements
                    .iter()
                    .zip(&questions)
                    .map(|(statement, (_, params))| {
                        Box::pin(maybe_done(<$inner>::query(self, statement, params)))
                    })
                    .collect();
                // A question is sent when it is polled first, so in this order.
                poll_fn(|context| {
                    let mut waiting = false;
                    for one in &mut asked {
                        waiting |= one.as_mut().poll(context).is_pending();
                    }
                    if waiting {
                        Poll::Pending
                    } else {
                        Poll::Ready(())
                    }
                })
                .await;
                let mut rows = [const { Vec::new() }; N];
                for (((sql, _), one), rows) in questions.iter().zip(&mut asked).zip(&mut rows) {
                    let answer = one.as_mut().take_output().expect("all have ended");
                    if answer.as_ref().is_err_and(is_outdated) {
                        self.forget(sql);
                    }
                    *rows = answer?;
                }
                Ok(rows)
            }
        }
    };
}

cached!(Client, tokio_postgres::Client);
cached!(Transaction<'_>, tokio_postgres::Transaction<'_>);
