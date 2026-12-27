//! Account registration and starting planets.

use platform_auth::AcceptedTerms;
use tokio_postgres::error::SqlState;
use tokio_postgres::Transaction;

use super::settings::load_starting_stock;
use super::settle::{map_planet_row, planet_select_sql};
use super::types::{map_write_db_error, parse_id, GameplayPlanetRow, GameplayWriteError};
use crate::auth::{insert_terms_acceptance, mark_address_verified, BY_LINK};
use crate::config::load_balance_settings;
use crate::oauth::insert_provider_identity;
use crate::{
    normalize_account_email, post_dark_matter, registration_with_invitation, AccountCreateError,
    AccountCreateInput, AccountRow, CommunicationEvidenceKey, Database, DbResult,
    GameplayStartingStock, ProviderPerson, RegistrationUniverseError,
};

pub const STARTING_DARK_MATTER: i64 = 1_500;
pub const COORDINATE_ALLOCATION_MAX_ATTEMPTS: usize = 3;

/// What belongs to a new account besides its name, address and password.
#[derive(Debug, Clone, Default)]
pub struct RegistrationDetails {
    pub accepted_terms: Option<AcceptedTerms>,
    pub provider: Option<ProviderRegistration>,
    pub invitation_hash: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct ProviderRegistration {
    pub provider: String,
    pub person: ProviderPerson,
    pub evidence: CommunicationEvidenceKey,
}

impl Database {
    /// [`Self::register_account_in_universe`] in the first open universe.
    pub async fn register_account_with_starting_state(
        &self,
        input: AccountCreateInput,
    ) -> Result<AccountRow, AccountCreateError> {
        self.register_account_in_universe(input, None).await
    }

    /// The first universe of this shard that takes new players.
    pub async fn first_open_universe(&self) -> DbResult<Option<i64>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                "SELECT id FROM universes WHERE id > 0 AND NOT invitation_only AND state = 'online' AND season_access(id,0)<>'ended'
                   AND CASE WHEN launch_at > statement_timestamp() THEN preregistration_open ELSE registration_open END
                 ORDER BY (launch_at > statement_timestamp()) IS TRUE, id LIMIT 1",
                &[],
            )
            .await
            .map(|row| row.map(|row| row.get("id")))
            .map_err(|error| error.to_string())
    }

    /// Creates an account with its home planet, research and score in one
    /// transaction. The universe, given or the first open one, is locked, so
    /// registration cannot close meanwhile.
    ///
    /// Names are unique on this shard only. Accounts of players are created
    /// through the shard directory, which reserves the name everywhere.
    pub async fn register_account_in_universe(
        &self,
        input: AccountCreateInput,
        universe_id: Option<i64>,
    ) -> Result<AccountRow, AccountCreateError> {
        self.register_account_with(input, universe_id, &RegistrationDetails::default())
            .await
    }

    /// [`Self::register_account_in_universe`] with what the person confirmed and
    /// the provider they came from, all or nothing.
    pub async fn register_account_with(
        &self,
        input: AccountCreateInput,
        universe_id: Option<i64>,
        details: &RegistrationDetails,
    ) -> Result<AccountRow, AccountCreateError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;
        let account = Self::register_account_in(&transaction, input, universe_id, details).await?;
        transaction
            .commit()
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?;
        Ok(account)
    }

    /// [`Self::register_account_with`] as a part of a larger change.
    pub(crate) async fn register_account_in(
        transaction: &Transaction<'_>,
        input: AccountCreateInput,
        universe_id: Option<i64>,
        details: &RegistrationDetails,
    ) -> Result<AccountRow, AccountCreateError> {
        let input = input.normalized();
        // Keep trusted provisioning and maintenance distinct from signups.
        // Public registration (including OAuth) supplies terms acceptance.
        if (details.accepted_terms.is_some()
            || details.provider.is_some()
            || details.invitation_hash.is_some())
            && crate::reserved_player_name(&input.username)
        {
            return Err(AccountCreateError::Duplicate);
        }
        let universe_id = registration_with_invitation(
            transaction,
            universe_id,
            details.invitation_hash.as_deref(),
        )
        .await
        .map_err(|error| match error {
            RegistrationUniverseError::Database(error) => AccountCreateError::Database(error),
            refused => AccountCreateError::RegistrationRefused(refused),
        })?;

        // A duplicate is an expected refusal. Raising a unique violation would
        // also write the conflicting email or username to PostgreSQL's log.
        let account_row = transaction
            .query_opt(
                "INSERT INTO users
                    (username, email, password_hash, universe_id,
                     is_admin, is_banned)
                 VALUES ($1, $2, $3, $4, FALSE, FALSE)
                 ON CONFLICT DO NOTHING
                 RETURNING id::TEXT AS id, username, email, password_hash,
                           CASE WHEN is_admin THEN 'admin' ELSE 'player' END AS role,
                           universe_id, is_banned",
                &[
                    &input.username,
                    &input.email,
                    &input.password_hash,
                    &universe_id,
                ],
            )
            .await
            .map_err(|error| AccountCreateError::Database(error.to_string()))?
            .ok_or(AccountCreateError::Duplicate)?;
        let account = map_account_row(&account_row);
        let account_id = account
            .id
            .parse::<i32>()
            .map_err(|_| AccountCreateError::Database("invalid created account id".to_string()))?;

        if input.password_hash != "!bot!" {
            transaction
                .execute(
                    "UPDATE users SET registration_review = 'pending' WHERE id = $1
                 AND EXISTS (SELECT 1 FROM universes WHERE id = $2 AND approval_required)",
                    &[&account_id, &universe_id],
                )
                .await
                .map_err(|e| AccountCreateError::Database(e.to_string()))?;
        }
        post_dark_matter(
            transaction,
            universe_id,
            account_id,
            STARTING_DARK_MATTER,
            "registration",
            "registration",
        )
        .await
        .map_err(AccountCreateError::Database)?;
        let stock = load_starting_stock(transaction, universe_id)
            .await
            .map_err(AccountCreateError::Database)?;
        create_home_planet(transaction, universe_id, account_id, &stock).await?;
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
        add_details(
            transaction,
            universe_id,
            account_id,
            &account.email,
            details,
        )
        .await?;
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

async fn add_details(
    transaction: &Transaction<'_>,
    universe_id: i64,
    account_id: i32,
    email: &str,
    details: &RegistrationDetails,
) -> Result<(), AccountCreateError> {
    let fault = |error: tokio_postgres::Error| {
        if error.code() == Some(&SqlState::UNIQUE_VIOLATION) {
            AccountCreateError::Duplicate
        } else {
            AccountCreateError::Database(error.to_string())
        }
    };
    if let Some(terms) = &details.accepted_terms {
        insert_terms_acceptance(transaction, account_id, terms)
            .await
            .map_err(fault)?;
    }
    let Some(ProviderRegistration {
        provider,
        person,
        evidence,
    }) = &details.provider
    else {
        return Ok(());
    };
    insert_provider_identity(transaction, account_id, provider, person)
        .await
        .map_err(fault)?;
    let checked = person.email_verified
        && person
            .email
            .as_deref()
            .is_some_and(|checked| normalize_account_email(checked) == email);
    if checked {
        mark_address_verified(
            transaction,
            universe_id,
            account_id,
            email,
            evidence,
            BY_LINK,
        )
        .await
        .map_err(|error| AccountCreateError::Database(format!("{error:?}")))?;
    }
    Ok(())
}

/// Puts the home planet on a free position between 4 and 12 (PLN-001). The
/// emptiest systems come first, from galaxy 1 on so that players can reach each
/// other, and within a galaxy in an order that looks random.
///
/// Registrations take turns. A colony ship does not wait for that turn, so the
/// chosen place may be taken after all; then the next one is tried.
async fn create_home_planet(
    transaction: &Transaction<'_>,
    universe_id: i64,
    account_id: i32,
    stock: &GameplayStartingStock,
) -> Result<(), AccountCreateError> {
    let fault = |error: tokio_postgres::Error| AccountCreateError::Database(error.to_string());
    let name = super::planet_names::default_planet_name(&[]);
    let size = load_balance_settings(transaction)
        .await
        .map_err(|error| AccountCreateError::Database(error.to_string()))?
        .fleet;
    transaction
        .query_one(
            "SELECT pg_advisory_xact_lock(
                hashtextextended('universus:coordinate:' || $1::BIGINT::TEXT, 0)
             )",
            &[&universe_id],
        )
        .await
        .map_err(fault)?;
    for _ in 0..COORDINATE_ALLOCATION_MAX_ATTEMPTS {
        let place = transaction
            .query_opt(
                "WITH occupied AS (
                    SELECT galaxy, system, COUNT(*) AS planets,
                           array_agg(position) AS positions
                    FROM planets WHERE universe_id = $1 GROUP BY galaxy, system
                 ), emptiest AS (
                    SELECT galaxy, system, COALESCE(occupied.positions, '{}') AS positions
                    FROM generate_series(1, $2::INTEGER) AS galaxy
                    CROSS JOIN generate_series(1, $3::INTEGER) AS system
                    LEFT JOIN occupied USING (galaxy, system)
                    WHERE NOT COALESCE(occupied.positions, '{}')
                              @> ARRAY(SELECT generate_series(4, LEAST(12, $4::INTEGER)))
                    ORDER BY COALESCE(occupied.planets, 0), galaxy,
                             hashint8extended(system, $1)
                    LIMIT 1
                 )
                 SELECT galaxy, system, position
                 FROM emptiest CROSS JOIN generate_series(4, LEAST(12, $4::INTEGER)) AS position
                 WHERE NOT position = ANY (positions)
                 ORDER BY hashint8extended(position, system::BIGINT + $1)
                 LIMIT 1",
                &[
                    &universe_id,
                    &size.max_galaxies,
                    &size.max_systems,
                    &size.max_positions,
                ],
            )
            .await
            .map_err(fault)?
            .ok_or(AccountCreateError::UniverseFull)?;
        let created = transaction
            .execute(
                "INSERT INTO planets
                    (user_id, universe_id, name, galaxy, system, position, metal, crystal,
                     deuterium, energy, last_resource_update)
                 VALUES ($1, $2, $9, $3, $4, $5, $6, $7, $8, 0,
                         GREATEST(clock_timestamp(), (SELECT launch_at FROM universes WHERE id = $2)))
                 ON CONFLICT DO NOTHING",
                &[
                    &account_id,
                    &universe_id,
                    &place.get::<_, i32>("galaxy"),
                    &place.get::<_, i32>("system"),
                    &place.get::<_, i32>("position"),
                    &stock.metal,
                    &stock.crystal,
                    &stock.deuterium,
                    &name,
                ],
            )
            .await
            .map_err(fault)?;
        if created == 1 {
            return Ok(());
        }
    }
    Err(AccountCreateError::Database(
        "every place chosen for the home planet was taken meanwhile".to_string(),
    ))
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
