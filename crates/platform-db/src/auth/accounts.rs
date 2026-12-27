//! Account identity used by the API authentication layer.

use crate::{Database, DbResult, RegistrationUniverseError};

/// Durable account identity used by the API authentication layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub id: String,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub role: String,
    pub universe_id: Option<i64>,
    pub is_banned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountCreateInput {
    pub username: String,
    pub email: String,
    pub password_hash: String,
}

impl AccountCreateInput {
    pub fn normalized(mut self) -> Self {
        self.username = self.username.trim().to_string();
        self.email = normalize_account_email(&self.email);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountCreateError {
    Duplicate,
    /// The universe does not exist or takes no new players.
    RegistrationRefused(RegistrationUniverseError),
    /// No free place for a home planet.
    UniverseFull,
    /// The account may exist all the same, if the answer to the commit was lost.
    Database(String),
}

impl Database {
    pub async fn account_repository_ready(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT to_regclass('public.users') IS NOT NULL
                    AND to_regclass('public.idx_users_username_normalized') IS NOT NULL
                    AND to_regclass('public.idx_users_email_normalized') IS NOT NULL
                    AND (SELECT COUNT(*) = 7
                         FROM information_schema.columns
                         WHERE table_schema = 'public'
                           AND table_name = 'users'
                           AND column_name IN ('id', 'username', 'email', 'password_hash',
                                               'last_login', 'is_admin', 'is_banned')) AS ready",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        if row.get::<_, bool>("ready") {
            Ok(())
        } else {
            Err(
                "users authentication schema is missing; run ordered database migrations"
                    .to_string(),
            )
        }
    }

    pub async fn create_account(
        &self,
        input: AccountCreateInput,
    ) -> Result<AccountRow, AccountCreateError> {
        self.register_account_with_starting_state(input).await
    }

    pub async fn account_by_normalized_email(&self, email: &str) -> DbResult<Option<AccountRow>> {
        let email = normalize_account_email(email);
        let read = || async {
            let client = self.pool.get().await.map_err(|error| error.to_string())?;
            let row = client
                .query_opt(
                    "SELECT id::TEXT AS id, username, email, password_hash,
                            CASE WHEN is_admin THEN 'admin' ELSE 'player' END AS role,
                            universe_id, is_banned
                     FROM users
                     WHERE LOWER(BTRIM(email)) = $1 AND season_owner_id IS NULL
                     LIMIT 1",
                    &[&email],
                )
                .await
                .map_err(|error| error.to_string())?;
            Ok(row.map(|row| map_account_row(&row)))
        };
        self.with_expired_ban_ended(read).await
    }

    pub async fn account_by_id(&self, account_id: &str) -> DbResult<Option<AccountRow>> {
        let Ok(account_id) = account_id.parse::<i32>() else {
            return Ok(None);
        };
        let read = || async {
            let client = self.pool.get().await.map_err(|error| error.to_string())?;
            let row = client
                .query_opt(
                    "SELECT id::TEXT AS id, username, email, password_hash,
                            CASE WHEN is_admin THEN 'admin' ELSE 'player' END AS role,
                            universe_id, is_banned
                     FROM users
                     WHERE id = $1
                     LIMIT 1",
                    &[&account_id],
                )
                .await
                .map_err(|error| error.to_string())?;
            Ok(row.map(|row| map_account_row(&row)))
        };
        self.with_expired_ban_ended(read).await
    }

    /// A ban ends at its time (ACT-003), also if no scheduler has run since.
    async fn with_expired_ban_ended<R, F>(&self, read: R) -> DbResult<Option<AccountRow>>
    where
        R: Fn() -> F,
        F: std::future::Future<Output = DbResult<Option<AccountRow>>>,
    {
        let account = read().await?;
        let banned = account
            .as_ref()
            .filter(|account| account.is_banned)
            .and_then(|account| account.id.parse().ok());
        match banned {
            Some(user_id)
                if self
                    .end_expired_ban(user_id)
                    .await
                    .map_err(|error| error.to_string())? =>
            {
                read().await
            }
            _ => Ok(account),
        }
    }

    /// Upgrade after successful authentication. Never overwrite a password
    /// changed concurrently by an account recovery or another login.
    pub async fn upgrade_password_hash(
        &self,
        account: &AccountRow,
        replacement: &str,
    ) -> DbResult<()> {
        let id = account
            .id
            .parse::<i32>()
            .map_err(|error| error.to_string())?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "UPDATE users SET password_hash = $3 WHERE id = $1 AND password_hash = $2 AND season_owner_id IS NULL",
                &[&id, &account.password_hash, &replacement],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub async fn update_account_last_login(&self, account_id: &str) -> DbResult<()> {
        let account_id = account_id
            .parse::<i32>()
            .map_err(|_| "invalid account id".to_string())?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let updated = client
            .execute(
                "UPDATE users SET last_login = now() WHERE id = $1",
                &[&account_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        if updated == 1 {
            Ok(())
        } else {
            Err("account disappeared before last-login update".to_string())
        }
    }
}

fn map_account_row(row: &tokio_postgres::Row) -> AccountRow {
    AccountRow {
        id: row.get::<_, String>("id"),
        username: row.get::<_, String>("username"),
        email: row.get::<_, String>("email"),
        password_hash: row.get::<_, String>("password_hash"),
        role: row.get::<_, String>("role"),
        universe_id: row.get::<_, Option<i64>>("universe_id"),
        is_banned: row.get::<_, bool>("is_banned"),
    }
}

pub fn normalize_account_email(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_input_normalizes_email_and_trims_username() {
        let input = AccountCreateInput {
            username: "  Commander  ".to_string(),
            email: "  COMMANDER@Example.COM ".to_string(),
            password_hash: "$argon2id$v=19$m=19456,t=2,p=1$example$hash".to_string(),
        }
        .normalized();

        assert_eq!(input.username, "Commander");
        assert_eq!(input.email, "commander@example.com");
        assert!(input.password_hash.starts_with("$argon2id$"));
    }

    #[test]
    fn account_email_normalization_is_idempotent() {
        let normalized = normalize_account_email(" A@B.COM ");
        assert_eq!(normalized, "a@b.com");
        assert_eq!(normalize_account_email(&normalized), normalized);
    }
}
