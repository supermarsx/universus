//! Player blocks (MSG-005).
//!
//! [`player_has_blocked`] is the one check, for messages, chat and invitations.
//! In a query over many rows, use the SQL function of the same name, for example
//! `NOT player_has_blocked($viewer, line.user_id, 'chat')`.
//!
//! The blocked player is never told, and a block does not prevent attacks.

use game_messaging::{check_optional_note, BLOCK_REASON_MAX_CHARS};
use tokio_postgres::GenericClient;

use crate::{Database, MessagingError};

pub const MAX_PLAYER_BLOCKS: i64 = 500;

/// What a block is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockArea {
    Messages,
    Chat,
    /// Alliance invitations, trade offers to the player and joint attacks. Only a
    /// block for everything covers these.
    Invitations,
}

impl BlockArea {
    fn key(self) -> &'static str {
        match self {
            Self::Messages => "messages",
            Self::Chat => "chat",
            Self::Invitations => "invitations",
        }
    }
}

/// What a block covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockScope {
    All,
    Chat,
    Messages,
}

impl BlockScope {
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Chat => "chat",
            Self::Messages => "messages",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        [Self::All, Self::Chat, Self::Messages]
            .into_iter()
            .find(|scope| scope.key() == key)
    }
}

/// Whether `owner_id` has blocked `other_id`. To refuse what one player sends to
/// another, the receiver is the owner. Never tell the sender the reason.
pub async fn player_has_blocked<C>(
    client: &C,
    owner_id: i32,
    other_id: i32,
    area: BlockArea,
) -> Result<bool, tokio_postgres::Error>
where
    C: GenericClient + Sync,
{
    client
        .query_one(
            "SELECT player_has_blocked($1, $2, $3) AS blocked",
            &[&owner_id, &other_id, &area.key()],
        )
        .await
        .map(|row| row.get("blocked"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockTarget<'a> {
    Id(i32),
    Username(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerBlockRow {
    pub blocked_user_id: i32,
    pub username: String,
    pub scope: String,
    pub reason: Option<String>,
}

impl Database {
    /// The player's own blocks, newest first.
    pub async fn list_player_blocks(
        &self,
        user_id: i32,
    ) -> Result<Vec<PlayerBlockRow>, MessagingError> {
        let client = self.pool.get().await?;
        Ok(client
            .query(
                "SELECT block.blocked_user_id, blocked.username, block.block_scope, block.reason
                 FROM player_blocks AS block
                 JOIN users AS blocked ON blocked.id = block.blocked_user_id
                 WHERE block.user_id = $1
                   AND (block.expires_at IS NULL OR block.expires_at > LOCALTIMESTAMP)
                 ORDER BY block.created_at DESC, block.id DESC",
                &[&user_id],
            )
            .await?
            .iter()
            .map(|row| PlayerBlockRow {
                blocked_user_id: row.get("blocked_user_id"),
                username: row.get("username"),
                scope: row.get("block_scope"),
                reason: row.get("reason"),
            })
            .collect())
    }

    /// Blocks a player of the caller's universe. A second block of the same player
    /// replaces the first.
    pub async fn block_player(
        &self,
        user_id: i32,
        target: BlockTarget<'_>,
        scope: BlockScope,
        reason: Option<&str>,
    ) -> Result<PlayerBlockRow, MessagingError> {
        let reason = check_optional_note(reason, "reason", BLOCK_REASON_MAX_CHARS)
            .map_err(MessagingError::Invalid)?;
        let (target_id, target_name) = match target {
            BlockTarget::Id(id) => (Some(id), None),
            BlockTarget::Username(name) => (None, Some(name)),
        };
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let universe_id = transaction
            .query_opt(
                "SELECT universe_id FROM users
                 WHERE id = $1 AND privacy_erased_at IS NULL FOR NO KEY UPDATE",
                &[&user_id],
            )
            .await?
            .ok_or(MessagingError::NotFound("Player"))?
            .get::<_, i64>("universe_id");
        // The lock makes a simultaneous erasure come first or wait.
        let target = transaction
            .query_opt(
                "SELECT id, username FROM users
                 WHERE universe_id = $1
                   AND (id = $2 OR LOWER(BTRIM(username)) = LOWER(BTRIM($3)))
                   AND privacy_erased_at IS NULL
                   AND COALESCE(account_status, 'active') <> 'deleted'
                 FOR KEY SHARE",
                &[&universe_id, &target_id, &target_name],
            )
            .await?
            .ok_or(MessagingError::NotFound("Player"))?;
        let blocked_user_id = target.get::<_, i32>("id");
        if blocked_user_id == user_id {
            return Err(MessagingError::Invalid(
                "You cannot block yourself".to_string(),
            ));
        }
        transaction
            .execute(
                "DELETE FROM player_blocks WHERE user_id = $1 AND blocked_user_id = $2",
                &[&user_id, &blocked_user_id],
            )
            .await?;
        let count = transaction
            .query_one(
                "SELECT COUNT(*) AS count FROM player_blocks WHERE user_id = $1",
                &[&user_id],
            )
            .await?
            .get::<_, i64>("count");
        if count >= MAX_PLAYER_BLOCKS {
            return Err(MessagingError::Conflict("Your block list is full"));
        }
        transaction
            .execute(
                "INSERT INTO player_blocks (user_id, blocked_user_id, block_scope, reason)
                 VALUES ($1, $2, $3, $4)",
                &[&user_id, &blocked_user_id, &scope.key(), &reason],
            )
            .await?;
        transaction.commit().await?;
        Ok(PlayerBlockRow {
            blocked_user_id,
            username: target.get("username"),
            scope: scope.key().to_string(),
            reason,
        })
    }

    /// `false` if there was no such block.
    pub async fn unblock_player(
        &self,
        user_id: i32,
        target: BlockTarget<'_>,
    ) -> Result<bool, MessagingError> {
        let (target_id, target_name) = match target {
            BlockTarget::Id(id) => (Some(id), None),
            BlockTarget::Username(name) => (None, Some(name)),
        };
        let client = self.pool.get().await?;
        Ok(client
            .execute(
                "DELETE FROM player_blocks AS block
                 USING users AS blocked
                 WHERE block.user_id = $1 AND blocked.id = block.blocked_user_id
                   AND (blocked.id = $2 OR LOWER(BTRIM(blocked.username)) = LOWER(BTRIM($3)))",
                &[&user_id, &target_id, &target_name],
            )
            .await?
            > 0)
    }
}
