//! Account registration and starting planets.

use tokio_postgres::error::SqlState;
use tokio_postgres::Transaction;

use super::settings::load_starting_stock;
use super::settle::{map_planet_row, planet_select_sql};
use super::types::{map_write_db_error, parse_id, GameplayPlanetRow, GameplayWriteError};
use crate::{AccountCreateError, AccountCreateInput, AccountRow, Database};

pub const STARTING_DARK_MATTER: i64 = 1_500;
pub const COORDINATE_ALLOCATION_MAX_ATTEMPTS: usize = 3;

impl Database {
    /// Create an account, allocate the first free universe coordinate, create
    /// its homeworld, research row, and score row in one transaction. Universe
    /// selection is server-owned: the first open universe is selected under a
    /// row lock and no universe identifier is accepted from the client.
    /// A transaction-scoped advisory lock serializes coordinate allocation;
    /// the planets unique constraint remains the final integrity boundary.
    pub async fn register_account_with_starting_state(
        &self,
        input: AccountCreateInput,
    ) -> Result<AccountRow, AccountCreateError> {
        let input = input.normalized();
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;

        let universe_id = transaction
            .query_opt(
                "SELECT id
                 FROM universes
                 WHERE registration_open
                 ORDER BY id
                 FOR SHARE
                 LIMIT 1",
                &[],
            )
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?
            .map(|row| row.get::<_, i64>("id"))
            .ok_or_else(|| {
                AccountCreateError::Database(
                    "registration is unavailable: no universe is open".to_string(),
                )
            })?;

        let account_row = match transaction
            .query_one(
                "INSERT INTO users
                    (username, email, password_hash, dark_matter, universe_id,
                     is_admin, is_banned)
                 VALUES ($1, $2, $3, $4, $5, FALSE, FALSE)
                 RETURNING id::TEXT AS id, username, email, password_hash,
                           CASE WHEN is_admin THEN 'admin' ELSE 'player' END AS role,
                           universe_id, is_banned",
                &[
                    &input.username,
                    &input.email,
                    &input.password_hash,
                    &(STARTING_DARK_MATTER as i32),
                    &universe_id,
                ],
            )
            .await
        {
            Ok(row) => row,
            Err(error) if error.code() == Some(&SqlState::UNIQUE_VIOLATION) => {
                return Err(AccountCreateError::Duplicate);
            }
            Err(error) => return Err(AccountCreateError::Database(error.to_string())),
        };
        let account = map_account_row(&account_row);
        let account_id = account
            .id
            .parse::<i32>()
            .map_err(|_| AccountCreateError::Database("invalid created account id".to_string()))?;

        let coordinate = next_available_coordinate(&transaction, universe_id)
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?
            .ok_or_else(|| {
                AccountCreateError::Database("universe has no free planet coordinates".to_string())
            })?;

        let stock = load_starting_stock(&*transaction)
            .await
            .map_err(AccountCreateError::Database)?;
        transaction
            .execute(
                "INSERT INTO planets
                    (user_id, universe_id, name, galaxy, system, position, metal, crystal,
                     deuterium, energy, last_resource_update)
                 VALUES ($1, $2, 'New Terra', $3, $4, $5, $6, $7, $8, 0, now())",
                &[
                    &account_id,
                    &universe_id,
                    &coordinate.0,
                    &coordinate.1,
                    &coordinate.2,
                    &stock.metal,
                    &stock.crystal,
                    &stock.deuterium,
                ],
            )
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;
        transaction
            .execute(
                "INSERT INTO player_scores (user_id)
                 VALUES ($1)
                 ON CONFLICT (user_id) DO NOTHING",
                &[&account_id],
            )
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;
        transaction
            .execute(
                "INSERT INTO research (user_id) VALUES ($1)
                 ON CONFLICT (user_id) DO NOTHING",
                &[&account_id],
            )
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;
        transaction
            .commit()
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;
        Ok(account)
    }

    /// Trusted provisioning primitive shared by registration and future
    /// colonization orchestration. It derives the universe from the persisted
    /// owner, serializes allocation per universe, and retries only whole
    /// transactions that PostgreSQL confirms did not commit. It is not an HTTP
    /// handler and deliberately does not accept a client-selected coordinate.
    pub async fn gameplay_provision_planet_at_next_coordinate(
        &self,
        user_id: &str,
        name: &str,
    ) -> Result<GameplayPlanetRow, GameplayWriteError> {
        let user_id = parse_id(user_id)?;
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(GameplayWriteError::Invalid(
                "planet name must contain 1-100 characters".to_string(),
            ));
        }

        let mut last_retry = None;
        for _ in 0..COORDINATE_ALLOCATION_MAX_ATTEMPTS {
            match self.try_provision_planet(user_id, name).await {
                Err(GameplayWriteError::Retryable(message)) => last_retry = Some(message),
                result => return result,
            }
        }
        Err(GameplayWriteError::Retryable(last_retry.unwrap_or_else(
            || "coordinate allocation retry budget exhausted".to_string(),
        )))
    }

    async fn try_provision_planet(
        &self,
        user_id: i32,
        name: &str,
    ) -> Result<GameplayPlanetRow, GameplayWriteError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| GameplayWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_write_db_error)?;
        let universe_id = transaction
            .query_opt(
                "SELECT universe_id FROM users WHERE id = $1 FOR SHARE",
                &[&user_id],
            )
            .await
            .map_err(map_write_db_error)?
            .map(|row| row.get::<_, i64>("universe_id"))
            .ok_or(GameplayWriteError::NotFound)?;
        let coordinate = next_available_coordinate(&transaction, universe_id)
            .await
            .map_err(map_write_db_error)?
            .ok_or(GameplayWriteError::UniverseFull)?;

        let inserted = transaction
            .query_one(
                "INSERT INTO planets
                    (user_id, universe_id, name, galaxy, system, position,
                     metal, crystal, deuterium, energy, last_resource_update)
                 VALUES ($1, $2, $3, $4, $5, $6, 0, 0, 0, 0, now())
                 RETURNING id",
                &[
                    &user_id,
                    &universe_id,
                    &name,
                    &coordinate.0,
                    &coordinate.1,
                    &coordinate.2,
                ],
            )
            .await;
        let planet_id = match inserted {
            Ok(row) => row.get::<_, i32>("id"),
            Err(error) if error.code() == Some(&SqlState::UNIQUE_VIOLATION) => {
                return Err(GameplayWriteError::Retryable(
                    "coordinate was claimed concurrently".to_string(),
                ));
            }
            Err(error) => return Err(map_write_db_error(error)),
        };
        let row = transaction
            .query_one(
                &format!("{} WHERE id = $1 AND user_id = $2", planet_select_sql()),
                &[&planet_id, &user_id],
            )
            .await
            .map_err(map_write_db_error)?;
        let planet = map_planet_row(&row);
        transaction.commit().await.map_err(map_write_db_error)?;
        Ok(planet)
    }
}

async fn next_available_coordinate(
    transaction: &Transaction<'_>,
    universe_id: i64,
) -> Result<Option<(i32, i32, i32)>, tokio_postgres::Error> {
    // The hashed advisory key namespaces the lock by universe while avoiding
    // a lossy BIGINT-to-INTEGER cast. The unique constraint remains the final
    // integrity boundary for writers that do not use this shared allocator.
    transaction
        .query_one(
            "SELECT pg_advisory_xact_lock(
                hashtextextended('universus:coordinate:' || $1::BIGINT::TEXT, 0)
             )",
            &[&universe_id],
        )
        .await?;
    transaction
        .query_opt(
            "SELECT coordinates.galaxy, coordinates.system, coordinates.position
             FROM (
                SELECT galaxy, system, position
                FROM generate_series(1, 9) AS galaxy
                CROSS JOIN generate_series(1, 499) AS system
                CROSS JOIN generate_series(1, 15) AS position
             ) AS coordinates
             LEFT JOIN planets p
               ON p.universe_id = $1
              AND p.galaxy = coordinates.galaxy
              AND p.system = coordinates.system
              AND p.position = coordinates.position
             WHERE p.id IS NULL
             ORDER BY coordinates.galaxy, coordinates.system, coordinates.position
             LIMIT 1",
            &[&universe_id],
        )
        .await
        .map(|row| {
            row.map(|row| {
                (
                    row.get::<_, i32>("galaxy"),
                    row.get::<_, i32>("system"),
                    row.get::<_, i32>("position"),
                )
            })
        })
}

fn map_account_row(row: &tokio_postgres::Row) -> AccountRow {
    AccountRow {
        id: row.get("id"),
        username: row.get("username"),
        email: row.get("email"),
        password_hash: row.get("password_hash"),
        role: row.get("role"),
        universe_id: row.get("universe_id"),
        is_banned: row.get("is_banned"),
    }
}
