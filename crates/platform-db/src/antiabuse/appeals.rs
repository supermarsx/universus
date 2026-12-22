//! What a banned player can say about the ban (ANT-010, ANT-011), and whom a
//! player lives with (ANT-008).

use crate::{Database, StaffError};

pub const APPEAL_MAX_CHARS: usize = 2_000;
/// More names than live in one home.
pub const MAX_HOUSEHOLD: i64 = 5;
const NAME_MAX_CHARS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BanAppeal {
    /// `open`, `accepted` or `rejected`.
    pub status: String,
    pub filed_at_unix: i64,
    pub decided_at_unix: Option<i64>,
    pub decision_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HouseholdDeclaration {
    pub name: String,
    pub declared_at_unix: i64,
}

impl Database {
    /// One for each ban, while it lasts.
    pub async fn file_ban_appeal(
        &self,
        user_id: i32,
        ban_id: i32,
        text: &str,
    ) -> Result<BanAppeal, StaffError> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > APPEAL_MAX_CHARS || text.contains('\0') {
            return Err(StaffError::Invalid("text"));
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let in_force: bool = transaction
            .query_opt(
                "SELECT ban.is_active AND ban.lifted_at IS NULL
                        AND COALESCE(ban.expires_at > now(), TRUE) AS in_force
                 FROM account_suspensions AS ban
                 JOIN users AS player ON player.id = ban.user_id
                 WHERE ban.id = $1 AND ban.user_id = $2 AND player.privacy_erased_at IS NULL
                 FOR UPDATE OF ban",
                &[&ban_id, &user_id],
            )
            .await?
            .ok_or(StaffError::NotFound)?
            .get("in_force");
        if !in_force {
            return Err(StaffError::Conflict("ban_over"));
        }
        let filed = transaction
            .execute(
                "INSERT INTO ban_appeals (ban_id, user_id, universe_id, appeal_text)
                 SELECT $1, id, universe_id, $3 FROM users
                 WHERE id = $2 AND universe_id IS NOT NULL
                 ON CONFLICT (ban_id) DO NOTHING",
                &[&ban_id, &user_id, &text],
            )
            .await?;
        if filed == 0 {
            return Err(StaffError::Conflict("already_appealed"));
        }
        transaction.commit().await?;
        self.ban_appeal(user_id, ban_id)
            .await?
            .ok_or(StaffError::NotFound)
    }

    pub async fn ban_appeal(
        &self,
        user_id: i32,
        ban_id: i32,
    ) -> Result<Option<BanAppeal>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT status, decision_reason,
                        EXTRACT(EPOCH FROM filed_at)::BIGINT AS filed_at,
                        EXTRACT(EPOCH FROM decided_at)::BIGINT AS decided_at
                 FROM ban_appeals WHERE ban_id = $1 AND user_id = $2",
                &[&ban_id, &user_id],
            )
            .await?
            .map(|row| BanAppeal {
                status: row.get("status"),
                filed_at_unix: row.get("filed_at"),
                decided_at_unix: row.get("decided_at"),
                decision_reason: row.get("decision_reason"),
            }))
    }

    /// Never says whether the name exists or has said the same.
    pub async fn declare_household(&self, user_id: i32, name: &str) -> Result<(), StaffError> {
        let name = name.trim().to_lowercase();
        if name.is_empty()
            || name.chars().count() > NAME_MAX_CHARS
            || name.chars().any(char::is_control)
        {
            return Err(StaffError::Invalid("name"));
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // Two requests at once must not both be the last one allowed.
        let row = transaction
            .query_opt(
                "SELECT universe_id, lower(username) = $2 AS is_self FROM users
                 WHERE id = $1 AND universe_id IS NOT NULL FOR NO KEY UPDATE",
                &[&user_id, &name],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        if row.get("is_self") {
            return Err(StaffError::Invalid("own_name"));
        }
        let others: i64 = transaction
            .query_one(
                "SELECT COUNT(*) AS others FROM household_declarations
                 WHERE user_id = $1 AND declared_name <> $2",
                &[&user_id, &name],
            )
            .await?
            .get("others");
        if others >= MAX_HOUSEHOLD {
            return Err(StaffError::Conflict("household_full"));
        }
        transaction
            .execute(
                "INSERT INTO household_declarations (user_id, universe_id, declared_name)
                 VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                &[&user_id, &row.get::<_, i64>("universe_id"), &name],
            )
            .await?;
        Ok(transaction.commit().await?)
    }

    pub async fn withdraw_household(&self, user_id: i32, name: &str) -> Result<bool, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .execute(
                "DELETE FROM household_declarations
                 WHERE user_id = $1 AND declared_name = $2",
                &[&user_id, &name.trim().to_lowercase()],
            )
            .await?
            > 0)
    }

    /// The player's own word only.
    pub async fn household(&self, user_id: i32) -> Result<Vec<HouseholdDeclaration>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query(
                "SELECT declared_name, EXTRACT(EPOCH FROM declared_at)::BIGINT AS declared_at
                 FROM household_declarations WHERE user_id = $1 ORDER BY declared_name",
                &[&user_id],
            )
            .await?
            .iter()
            .map(|row| HouseholdDeclaration {
                name: row.get("declared_name"),
                declared_at_unix: row.get("declared_at"),
            })
            .collect())
    }
}
