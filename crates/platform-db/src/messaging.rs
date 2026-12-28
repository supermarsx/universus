//! Private messages, the inbox and reports to moderators (MSG-001 to MSG-009).
//!
//! The inbox is the table `messages`. Battle, missile and espionage reports are in it as a
//! reference to their own tables, written by triggers on those tables; they are
//! read here only through the same conditions as in `reports.rs` and `missiles.rs`.
//!
//! Staff have no access to messages except [`open_reported_message`].

use std::fmt;

mod edits;

use game_messaging::{
    check_body, check_command_id, check_optional_note, check_subject, MessageKind, ReportReason,
    REPORT_CONTEXT_MESSAGES, REPORT_NOTE_MAX_CHARS,
};
use sha2::{Digest, Sha256};
use tokio_postgres::error::SqlState;
use tokio_postgres::{GenericClient, Row, Transaction};

use crate::{
    email_is_verified, notify, older_than, player_has_blocked, BlockArea, Database,
    NotificationInput, NotifyError,
};

pub const MAX_MESSAGE_PAGE: i64 = 100;
pub const MAX_REPORTS_PER_HOUR: i64 = 20;
const SEND_WINDOW_SECONDS: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessagingError {
    NotFound(&'static str),
    /// No such player, erased, in another universe, or has blocked the sender. The
    /// caller learns only that nothing was sent.
    Undeliverable,
    /// The sender has blocked the recipient.
    BlockedByYou,
    Restricted,
    /// Only accounts with a verified address write to others (IDN-005).
    EmailUnverified,
    Conflict(&'static str),
    /// The key was used for another message.
    IdempotencyConflict,
    Invalid(String),
    RateLimited {
        retry_after_seconds: i64,
    },
    /// Rolled back because of a concurrent change. The same call may succeed.
    Retryable(String),
    Database(String),
}

impl fmt::Display for MessagingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(what) => write!(formatter, "{what} not found"),
            Self::Undeliverable => formatter.write_str(
                "Message not sent. No player with this name can receive messages from you",
            ),
            Self::BlockedByYou => {
                formatter.write_str("You have blocked this player. Remove the block to write")
            }
            Self::Restricted => formatter.write_str("This account is restricted"),
            Self::EmailUnverified => {
                formatter.write_str("Verify your email address before you write messages")
            }
            Self::Conflict(message) => formatter.write_str(message),
            Self::IdempotencyConflict => {
                formatter.write_str("commandId was already used for another message")
            }
            Self::Invalid(message) => formatter.write_str(message),
            Self::RateLimited {
                retry_after_seconds,
            } => write!(
                formatter,
                "Too many at once; try again in {retry_after_seconds} seconds"
            ),
            Self::Retryable(error) => write!(formatter, "concurrent change: {error}"),
            Self::Database(error) => write!(formatter, "messaging database error: {error}"),
        }
    }
}

impl std::error::Error for MessagingError {}

impl From<tokio_postgres::Error> for MessagingError {
    fn from(error: tokio_postgres::Error) -> Self {
        let text = error
            .as_db_error()
            .map_or_else(|| error.to_string(), |error| error.message().to_string());
        match error.code() {
            Some(
                &SqlState::T_R_DEADLOCK_DETECTED
                | &SqlState::T_R_SERIALIZATION_FAILURE
                | &SqlState::LOCK_NOT_AVAILABLE,
            ) => Self::Retryable(text),
            _ => Self::Database(text),
        }
    }
}

impl From<deadpool_postgres::PoolError> for MessagingError {
    fn from(error: deadpool_postgres::PoolError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<NotifyError> for MessagingError {
    fn from(error: NotifyError) -> Self {
        match error {
            NotifyError::Database(error) => error.into(),
            error => Self::Database(error.to_string()),
        }
    }
}

type MessagingResult<T> = Result<T, MessagingError>;

#[derive(Debug, Clone, Copy)]
pub struct MessageSendInput<'a> {
    /// The same for every retry of one send.
    pub command_id: &'a str,
    pub recipient: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageSendResult {
    pub message_id: i32,
    pub sent_at: String,
    /// This was a retry; the message had been stored before.
    pub already_sent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageBox {
    Inbox,
    /// What the player wrote to others. Circulars are only in inboxes.
    Outbox,
}

/// The other player of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageParty {
    pub user_id: i32,
    /// `None` for an erased account.
    pub username: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageReportKind {
    Battle,
    Missiles,
    Espionage,
}

/// Where the reader finds the report itself, and the outcome in short.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageReportRef {
    pub kind: MessageReportKind,
    /// Each kind counts its own reports.
    pub report_id: i32,
    pub galaxy: i32,
    pub system: i32,
    pub position: i32,
    /// Battles and missiles: `attacker` or `defender`.
    pub role: Option<String>,
    /// Battles only.
    pub winner: Option<String>,
    /// Missiles only, for example `hit` or `target_gone`.
    pub outcome: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub id: i32,
    pub kind: MessageKind,
    /// From the outbox: the reader wrote it.
    pub sent_by_reader: bool,
    /// The sender in the inbox, the recipient in the outbox. `None` for reports and
    /// system messages.
    pub other: Option<MessageParty>,
    /// Empty for reports.
    pub subject: String,
    /// Only for one opened message.
    pub body: Option<String>,
    /// Always `false` in the outbox: senders are not told what was read.
    pub unread: bool,
    pub sent_at: String,
    pub edited_at: Option<String>,
    /// The sender's current, opted-in DM role, including in their outbox.
    pub staff_badge: Option<String>,
    pub alliance_tag: Option<String>,
    pub report: Option<MessageReportRef>,
}

const MESSAGE_COLUMNS: &str = "message.id, message.message_type, message.subject,
    to_char(message.sent_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS sent_at,
    message.metadata ->> 'allianceTag' AS alliance_tag,
    message.metadata ->> 'editedAt' AS edited_at,
    CASE WHEN message.message_type = 'player_message'
         THEN visible_staff_badge(message.from_user_id, 'messages'::text) END AS staff_badge,
    message.to_user_id = $1 AND NOT message.is_read AS unread,
    message.to_user_id <> $1 AS sent_by_reader,
    other.id AS other_id,
    CASE WHEN other.privacy_erased_at IS NULL THEN other.username END AS other_name,
    COALESCE(battle.id, strike.id, spy.id) AS report_id,
    CASE WHEN battle.id IS NOT NULL THEN 'battle'
         WHEN strike.id IS NOT NULL THEN 'missiles' ELSE 'espionage' END AS report_kind,
    COALESCE(battle.planet_galaxy, strike.target_galaxy, spy.target_galaxy) AS galaxy,
    COALESCE(battle.planet_system, strike.target_system, spy.target_system) AS system,
    COALESCE(battle.planet_position, strike.target_position, spy.target_position) AS position,
    CASE WHEN COALESCE(battle.id, strike.id) IS NULL THEN NULL
         WHEN battle.id IS NOT NULL THEN combat_report_side(battle.id, $1)
         WHEN strike.attacker_id = $1 THEN 'attacker'
         ELSE 'defender' END AS role,
    battle.winner, strike.outcome";

const MESSAGE_SOURCE: &str = "FROM messages AS message
    LEFT JOIN users AS other ON other.id = CASE WHEN message.to_user_id = $1
        THEN message.from_user_id ELSE message.to_user_id END
    LEFT JOIN combat_reports AS battle ON battle.id = message.combat_report_id
        AND battle.id IN (SELECT combat_reports_readable_by($1))
    LEFT JOIN missile_attacks AS strike ON strike.id = message.missile_attack_id
        AND $1 IN (SELECT missile_report_readers(strike))
    LEFT JOIN espionage_reports AS spy ON spy.id = message.espionage_report_id
        AND spy.spy_id = $1";

impl Database {
    /// Stores one message for a player of the same universe. `Ok` means stored.
    pub async fn send_player_message(
        &self,
        sender_id: i32,
        input: &MessageSendInput<'_>,
    ) -> MessagingResult<MessageSendResult> {
        self.send_player_message_to(sender_id, None, input).await
    }

    /// A chat action identifies the intended recipient even if a name changes hands.
    pub async fn send_player_message_to(
        &self,
        sender_id: i32,
        expected_id: Option<i32>,
        input: &MessageSendInput<'_>,
    ) -> MessagingResult<MessageSendResult> {
        let command_id = check_command_id(input.command_id).map_err(MessagingError::Invalid)?;
        let subject = check_subject(input.subject).map_err(MessagingError::Invalid)?;
        let body = check_body(input.body).map_err(MessagingError::Invalid)?;
        let recipient = input.recipient.trim();
        if recipient.is_empty() {
            return Err(MessagingError::Invalid(
                "The message has no recipient".to_string(),
            ));
        }
        // PostgreSQL text cannot hold it, and no name has one.
        if recipient.contains('\0') {
            return Err(MessagingError::Undeliverable);
        }
        let fingerprint = send_fingerprint(recipient, &subject, &body, expected_id);

        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // One send of a player at a time, so that retries and the limit hold.
        let universe_id = lock_player(&transaction, sender_id).await?;
        if !email_is_verified(&*transaction, sender_id).await? {
            return Err(MessagingError::EmailUnverified);
        }
        let earlier = transaction
            .query_opt(
                "SELECT id, request_fingerprint,
                        to_char(sent_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
                            AS sent_at
                 FROM messages WHERE from_user_id = $1 AND command_id = $2",
                &[&sender_id, &command_id],
            )
            .await?;
        if let Some(row) = earlier {
            if row
                .get::<_, Option<Vec<u8>>>("request_fingerprint")
                .as_deref()
                != Some(&fingerprint[..])
            {
                return Err(MessagingError::IdempotencyConflict);
            }
            return Ok(MessageSendResult {
                message_id: row.get("id"),
                sent_at: row.get("sent_at"),
                already_sent: true,
            });
        }
        ensure_send_limit(&transaction, sender_id).await?;

        // The lock makes a simultaneous erasure come first or wait.
        let recipient_id = transaction
            .query_opt(
                "SELECT id FROM users
                 WHERE universe_id = $1 AND LOWER(BTRIM(username)) = LOWER($2)
                   AND privacy_erased_at IS NULL
                   AND COALESCE(account_status, 'active') <> 'deleted'
                 FOR KEY SHARE",
                &[&universe_id, &recipient],
            )
            .await?
            .ok_or(MessagingError::Undeliverable)?
            .get::<_, i32>("id");
        if expected_id.is_some_and(|id| id != recipient_id) {
            return Err(MessagingError::Undeliverable);
        }
        if recipient_id == sender_id {
            return Err(MessagingError::Invalid(
                "You cannot write to yourself".to_string(),
            ));
        }
        ensure_delivery(&transaction, sender_id, recipient_id).await?;
        let row = transaction
            .query_one(
                "INSERT INTO messages
                    (from_user_id, to_user_id, subject, content, message_type,
                     command_id, request_fingerprint, sent_at)
                 VALUES ($1, $2, $3, $4, 'player_message', $5, $6, clock_timestamp())
                 RETURNING id,
                    to_char(sent_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
                        AS sent_at",
                &[
                    &sender_id,
                    &recipient_id,
                    &subject,
                    &body,
                    &command_id,
                    &&fingerprint[..],
                ],
            )
            .await?;
        // No name in it: it would outlive the erasure of the sender's account.
        let notice = NotificationInput {
            reference: Some(("message", row.get("id"))),
            metadata: Some(
                serde_json::json!({ "event": "private_message", "fromUserId": sender_id }),
            ),
            ..NotificationInput::of(recipient_id, "private_message")
        };
        notify(&transaction, &notice).await?;
        transaction.commit().await?;
        Ok(MessageSendResult {
            message_id: row.get("id"),
            sent_at: row.get("sent_at"),
            already_sent: false,
        })
    }

    /// One page, newest first, without the texts. `before` continues after the last
    /// id of the previous page.
    pub async fn list_player_messages(
        &self,
        user_id: i32,
        message_box: MessageBox,
        kind: Option<MessageKind>,
        before: Option<i32>,
        limit: i64,
    ) -> MessagingResult<Vec<MessageRow>> {
        let limit = limit.clamp(1, MAX_MESSAGE_PAGE);
        let client = self.pool.get().await?;
        let rows = match message_box {
            MessageBox::Inbox => {
                let types = kind.map(|kind| kind.stored_types().to_vec());
                client
                    .query(
                        &format!(
                            "SELECT {MESSAGE_COLUMNS} {MESSAGE_SOURCE}
                             WHERE message.to_user_id = $1 AND message.recipient_deleted_at IS NULL
                               AND ($2::TEXT[] IS NULL OR message.message_type = ANY ($2))
                               AND {}
                             ORDER BY message.sent_at DESC, message.id DESC LIMIT $4",
                            older_than("messages", "message.", "sent_at", "$3::INTEGER")
                        ),
                        &[&user_id, &types, &before, &limit],
                    )
                    .await?
            }
            MessageBox::Outbox if kind.is_some_and(|kind| kind != MessageKind::Player) => {
                Vec::new()
            }
            MessageBox::Outbox => {
                client
                    .query(
                        &format!(
                            "SELECT {MESSAGE_COLUMNS} {MESSAGE_SOURCE}
                             WHERE message.from_user_id = $1
                               AND message.message_type = 'player_message'
                               AND message.sender_deleted_at IS NULL
                               AND {}
                             ORDER BY message.sent_at DESC, message.id DESC LIMIT $3",
                            older_than("messages", "message.", "sent_at", "$2::INTEGER")
                        ),
                        &[&user_id, &before, &limit],
                    )
                    .await?
            }
        };
        rows.iter().map(message_row).collect()
    }

    /// One message with its text, if it is in the player's inbox or outbox. Opening
    /// a received message marks it as read.
    pub async fn open_player_message(
        &self,
        user_id: i32,
        message_id: i32,
    ) -> MessagingResult<MessageRow> {
        let client = self.pool.get().await?;
        let row = client
            .query_opt(
                &format!(
                    "SELECT {MESSAGE_COLUMNS}, message.content {MESSAGE_SOURCE}
                     WHERE message.id = $2
                       AND ((message.to_user_id = $1 AND message.recipient_deleted_at IS NULL)
                         OR (message.from_user_id = $1 AND message.sender_deleted_at IS NULL
                             AND message.message_type = 'player_message'))"
                ),
                &[&user_id, &message_id],
            )
            .await?
            .ok_or(MessagingError::NotFound("Message"))?;
        let mut message = message_row(&row)?;
        message.body = Some(if message.report.is_some() {
            String::new()
        } else {
            row.get("content")
        });
        if message.unread {
            client
                .execute(
                    "UPDATE messages SET is_read = TRUE
                     WHERE id = $1 AND to_user_id = $2 AND NOT is_read",
                    &[&message_id, &user_id],
                )
                .await?;
            message.unread = false;
        }
        Ok(message)
    }

    /// Unread messages per group; groups without any are left out.
    pub async fn unread_player_messages(
        &self,
        user_id: i32,
    ) -> MessagingResult<Vec<(MessageKind, i64)>> {
        let client = self.pool.get().await?;
        let mut counts = Vec::<(MessageKind, i64)>::new();
        for row in client
            .query(
                "SELECT message_type, COUNT(*) AS count FROM messages
                 WHERE to_user_id = $1 AND recipient_deleted_at IS NULL AND NOT is_read
                 GROUP BY message_type",
                &[&user_id],
            )
            .await?
        {
            let kind = kind_of(&row)?;
            let count = row.get::<_, i64>("count");
            match counts.iter_mut().find(|(present, _)| *present == kind) {
                Some((_, total)) => *total += count,
                None => counts.push((kind, count)),
            }
        }
        counts.sort_unstable();
        Ok(counts)
    }

    /// Marks the inbox, or one group of it, as read up to and including `up_to`, so
    /// that what arrived meanwhile stays unread. Returns how many changed.
    pub async fn mark_player_messages_read(
        &self,
        user_id: i32,
        kind: Option<MessageKind>,
        up_to: i32,
    ) -> MessagingResult<u64> {
        let types = kind.map(|kind| kind.stored_types().to_vec());
        let client = self.pool.get().await?;
        Ok(client
            .execute(
                &format!(
                    "UPDATE messages SET is_read = TRUE
                     WHERE to_user_id = $1 AND recipient_deleted_at IS NULL AND NOT is_read
                       AND (id = $2 OR {})
                       AND ($3::TEXT[] IS NULL OR message_type = ANY ($3))",
                    older_than("messages", "", "sent_at", "$2::INTEGER")
                ),
                &[&user_id, &up_to, &types],
            )
            .await?)
    }

    /// Hides a message from the caller only (MSG-004). A report itself stays.
    pub async fn delete_player_message(
        &self,
        user_id: i32,
        message_id: i32,
    ) -> MessagingResult<()> {
        let client = self.pool.get().await?;
        let changed = client
            .execute(
                "UPDATE messages
                 SET recipient_deleted_at = CASE WHEN to_user_id = $1
                         THEN COALESCE(recipient_deleted_at, now()) ELSE recipient_deleted_at END,
                     sender_deleted_at = CASE WHEN from_user_id = $1
                         THEN COALESCE(sender_deleted_at, now()) ELSE sender_deleted_at END
                 WHERE id = $2
                   AND ((to_user_id = $1 AND recipient_deleted_at IS NULL)
                     OR (from_user_id = $1 AND sender_deleted_at IS NULL
                         AND message_type = 'player_message'))",
                &[&user_id, &message_id],
            )
            .await?;
        if changed == 0 {
            return Err(MessagingError::NotFound("Message"));
        }
        Ok(())
    }

    /// Reports a received message to the moderators (MSG-006, MSG-007). This opens
    /// it and up to five earlier ones between the same two players to them, and
    /// nothing else. A circular is one item, whoever reports it.
    pub async fn report_player_message(
        &self,
        reporter_id: i32,
        message_id: i32,
        reason: ReportReason,
        note: Option<&str>,
    ) -> MessagingResult<i64> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        lock_player(&transaction, reporter_id).await?;
        let message = transaction
            .query_opt(
                "SELECT from_user_id, message_type,
                        CASE WHEN metadata ->> 'circularId' ~ '^[0-9]{1,9}$'
                             THEN (metadata ->> 'circularId')::BIGINT END AS circular_id
                 FROM messages
                 WHERE id = $1 AND to_user_id = $2 AND recipient_deleted_at IS NULL
                 FOR SHARE",
                &[&message_id, &reporter_id],
            )
            .await?
            .ok_or(MessagingError::NotFound("Message"))?;
        let sender_id = message
            .get::<_, Option<i32>>("from_user_id")
            .filter(|sender| *sender != reporter_id)
            .ok_or_else(|| {
                MessagingError::Invalid("Only messages of other players can be reported".into())
            })?;
        let (kind, subject_id) = match (
            message.get::<_, &str>("message_type"),
            message.get::<_, Option<i64>>("circular_id"),
        ) {
            ("alliance_circular", Some(circular)) => (ReportedKind::AllianceCircular, circular),
            _ => (ReportedKind::PrivateMessage, i64::from(message_id)),
        };
        let case_id = file_player_report(
            &transaction,
            &PlayerReport {
                reporter_id,
                kind,
                subject_id,
                accused_id: Some(sender_id),
                reason,
                note,
                reported_text: None,
            },
        )
        .await?;
        transaction
            .execute(
                "INSERT INTO moderation_case_messages (case_id, message_id, is_context)
                 VALUES ($1, $2, FALSE) ON CONFLICT DO NOTHING",
                &[&case_id, &message_id],
            )
            .await?;
        if kind == ReportedKind::PrivateMessage {
            transaction
                .execute(
                    "INSERT INTO moderation_case_messages (case_id, message_id, is_context)
                     SELECT $1, earlier.id, TRUE
                     FROM messages AS earlier
                     JOIN messages AS reported ON reported.id = $2
                     WHERE (earlier.sent_at, earlier.id) < (reported.sent_at, reported.id)
                       AND earlier.message_type = 'player_message'
                       AND earlier.metadata->>'retractedAt' IS NULL
                       AND ((earlier.from_user_id = $3 AND earlier.to_user_id = $4)
                         OR (earlier.from_user_id = $4 AND earlier.to_user_id = $3))
                       AND NOT EXISTS (SELECT 1 FROM moderation_case_messages
                                       WHERE case_id = $1 AND is_context)
                     ORDER BY earlier.sent_at DESC, earlier.id DESC LIMIT $5
                     FOR SHARE OF earlier
                     ON CONFLICT DO NOTHING",
                    &[
                        &case_id,
                        &message_id,
                        &reporter_id,
                        &sender_id,
                        &REPORT_CONTEXT_MESSAGES,
                    ],
                )
                .await?;
        }
        transaction.commit().await?;
        Ok(case_id)
    }

    /// Reports the name of a player of the caller's universe.
    pub async fn report_player_name(
        &self,
        reporter_id: i32,
        player_id: i32,
        reason: ReportReason,
        note: Option<&str>,
    ) -> MessagingResult<i64> {
        self.report_profile(
            reporter_id,
            player_id,
            ReportedKind::PlayerName,
            reason,
            note,
        )
        .await
    }

    pub async fn report_profile(
        &self,
        reporter_id: i32,
        player_id: i32,
        kind: ReportedKind,
        reason: ReportReason,
        note: Option<&str>,
    ) -> MessagingResult<i64> {
        if !matches!(
            kind,
            ReportedKind::PlayerName | ReportedKind::PlayerBio | ReportedKind::PlayerProfile
        ) {
            return Err(MessagingError::Invalid("Invalid profile subject".into()));
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let universe_id = lock_player(&transaction, reporter_id).await?;
        if player_id == reporter_id {
            return Err(MessagingError::Invalid(
                "You cannot report yourself".to_string(),
            ));
        }
        let row = transaction
            .query_opt(
                "SELECT username::text, COALESCE(bio,'') AS bio, profile_flag,
                    (SELECT cosmetic_code FROM player_cosmetics
                     WHERE user_id = users.id AND kind = 'avatar' AND worn) AS avatar
             FROM users WHERE id=$1 AND universe_id=$2 AND privacy_erased_at IS NULL
               AND NOT privacy_erasure_pending AND NOT privacy_restriction_active
               AND deleted_at IS NULL AND account_status IS DISTINCT FROM 'deleted'
             FOR SHARE",
                &[&player_id, &universe_id],
            )
            .await?
            .ok_or(MessagingError::NotFound("Player"))?;
        let name = match kind {
            ReportedKind::PlayerName => row.get::<_, String>("username"),
            ReportedKind::PlayerBio => row.get::<_, String>("bio"),
            _ => format!(
                "{}\n{} · {}\n{}",
                row.get::<_, String>("username"),
                row.get::<_, Option<String>>("profile_flag")
                    .unwrap_or_default(),
                row.get::<_, Option<String>>("avatar").unwrap_or_default(),
                row.get::<_, String>("bio")
            ),
        };
        if name.trim().is_empty() {
            return Err(MessagingError::NotFound("Player"));
        }
        let case_id = file_player_report(
            &transaction,
            &PlayerReport {
                reporter_id,
                kind,
                subject_id: i64::from(player_id),
                accused_id: Some(player_id),
                reason,
                note,
                reported_text: Some(&name),
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(case_id)
    }

    /// Match both coordinates and owner. A stale selection must never report
    /// the next player who colonized a position.
    pub async fn report_world_name(
        &self,
        reporter_id: i32,
        player_id: i32,
        at: [i32; 3],
        reason: ReportReason,
        note: Option<&str>,
    ) -> MessagingResult<i64> {
        if reporter_id == player_id {
            return Err(MessagingError::Invalid(
                "You cannot report yourself".to_string(),
            ));
        }
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let universe = lock_player(&tx, reporter_id).await?;
        let row=tx.query_opt(
            "SELECT p.id, concat('[',p.galaxy,':',p.system,':',p.position,'] ',p.name,
                    chr(10) || m.name) AS shown
             FROM planets p JOIN users u ON u.id=p.user_id AND u.universe_id=p.universe_id
             LEFT JOIN moons m ON m.planet_id=p.id AND m.destroyed_at IS NULL
             WHERE p.universe_id=$1 AND p.user_id=$2 AND p.galaxy=$3 AND p.system=$4 AND p.position=$5
               AND u.privacy_erased_at IS NULL AND NOT u.privacy_restriction_active AND NOT u.privacy_erasure_pending
               AND u.deleted_at IS NULL AND u.account_status IS DISTINCT FROM 'deleted' FOR SHARE OF p",
            &[&universe,&player_id,&at[0],&at[1],&at[2]]).await?.ok_or(MessagingError::NotFound("Planet"))?;
        let id = file_player_report(
            &tx,
            &PlayerReport {
                reporter_id,
                kind: ReportedKind::WorldName,
                subject_id: i64::from(row.get::<_, i32>("id")),
                accused_id: Some(player_id),
                reason,
                note,
                reported_text: Some(row.get("shown")),
            },
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Reports the name, tag and description of an alliance of the caller's universe.
    pub async fn report_alliance_text(
        &self,
        reporter_id: i32,
        alliance_id: i32,
        reason: ReportReason,
        note: Option<&str>,
    ) -> MessagingResult<i64> {
        self.report_alliance_content(reporter_id, alliance_id, false, reason, note)
            .await
    }

    pub async fn report_alliance_content(
        &self,
        reporter_id: i32,
        alliance_id: i32,
        name_only: bool,
        reason: ReportReason,
        note: Option<&str>,
    ) -> MessagingResult<i64> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let universe_id = lock_player(&transaction, reporter_id).await?;
        let alliance = transaction
            .query_opt(
                "SELECT alliance.founder_id,
                        concat('[', alliance.tag, '] ', alliance.name,
                               CASE WHEN NOT $3 THEN chr(10) || NULLIF(alliance.description, '') END) AS shown
                 FROM alliances AS alliance
                 JOIN users AS founder ON founder.id = alliance.founder_id
                 WHERE alliance.id = $1 AND founder.universe_id = $2
                   AND founder.privacy_erased_at IS NULL AND alliance.disbanded_at IS NULL
                 FOR SHARE OF alliance, founder",
                &[&alliance_id, &universe_id, &name_only],
            )
            .await?
            .ok_or(MessagingError::NotFound("Alliance"))?;
        let case_id = file_player_report(
            &transaction,
            &PlayerReport {
                reporter_id,
                kind: if name_only {
                    ReportedKind::AllianceName
                } else {
                    ReportedKind::AllianceText
                },
                subject_id: i64::from(alliance_id),
                accused_id: Some(alliance.get("founder_id")),
                reason,
                note,
                reported_text: Some(alliance.get("shown")),
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(case_id)
    }
}

// ---------------------------------------------------------------------------
// Reports, for other parts of the game and for staff
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportedKind {
    PrivateMessage,
    AllianceCircular,
    ChatLine,
    PlayerName,
    PlayerProfile,
    PlayerBio,
    WorldName,
    AllianceName,
    AllianceText,
}

impl ReportedKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::PrivateMessage => "private_message",
            Self::AllianceCircular => "alliance_circular",
            Self::ChatLine => "chat_line",
            Self::PlayerName => "player_name",
            Self::PlayerProfile => "player_profile",
            Self::PlayerBio => "player_bio",
            Self::WorldName => "world_name",
            Self::AllianceName => "alliance_name",
            Self::AllianceText => "alliance_text",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PlayerReport<'a> {
    pub reporter_id: i32,
    pub kind: ReportedKind,
    pub subject_id: i64,
    pub accused_id: Option<i32>,
    pub reason: ReportReason,
    pub note: Option<&'a str>,
    /// Text that everyone could read, as it was. Never that of a private message.
    pub reported_text: Option<&'a str>,
}

/// Adds a report to the case of the reported item, or opens one (MSG-007). The
/// caller has checked that the reporter can see the item. Reporting it again
/// changes nothing, unless its text has changed since. A closed case opens again
/// for a new reporter or a new text.
pub async fn file_player_report(
    transaction: &Transaction<'_>,
    report: &PlayerReport<'_>,
) -> MessagingResult<i64> {
    let note = check_optional_note(report.note, "note", REPORT_NOTE_MAX_CHARS)
        .map_err(MessagingError::Invalid)?;
    let universe_id = lock_player(transaction, report.reporter_id).await?;
    let case_id = transaction
        .query_one(
            "INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (subject_kind, subject_id)
                 DO UPDATE SET accused_id = moderation_cases.accused_id
             RETURNING id",
            &[
                &universe_id,
                &report.kind.key(),
                &report.subject_id,
                &report.accused_id,
            ],
        )
        .await?
        .get::<_, i64>("id");
    let known = transaction
        .query_one(
            "SELECT EXISTS (
                SELECT 1 FROM moderation_reports
                WHERE case_id = $1 AND reporter_id = $2
                  AND reported_text IS NOT DISTINCT FROM $3::TEXT) AS known",
            &[&case_id, &report.reporter_id, &report.reported_text],
        )
        .await?
        .get::<_, bool>("known");
    if known {
        return Ok(case_id);
    }
    let wait = transaction
        .query_opt(
            "SELECT GREATEST(1, seconds_left(reported_at, 3600)) AS wait
             FROM moderation_reports
             WHERE reporter_id = $1 AND reported_at > statement_timestamp() - INTERVAL '1 hour'
             ORDER BY reported_at DESC OFFSET $2 LIMIT 1",
            &[&report.reporter_id, &(MAX_REPORTS_PER_HOUR - 1)],
        )
        .await?;
    if let Some(row) = wait {
        return Err(MessagingError::RateLimited {
            retry_after_seconds: row.get("wait"),
        });
    }
    transaction
        .execute(
            "INSERT INTO moderation_reports
                (case_id, reporter_id, reason, note, reported_text, reported_at)
             VALUES ($1, $2, $3, $4, $5, clock_timestamp())
             ON CONFLICT (case_id, reporter_id) DO UPDATE
             SET reason = EXCLUDED.reason, note = EXCLUDED.note,
                 reported_text = EXCLUDED.reported_text, reported_at = EXCLUDED.reported_at",
            &[
                &case_id,
                &report.reporter_id,
                &report.reason.key(),
                &note,
                &report.reported_text,
            ],
        )
        .await?;
    transaction
        .execute(
            "UPDATE moderation_cases
             SET status = 'open', closed_at = NULL, last_reported_at = clock_timestamp()
             WHERE id = $1",
            &[&case_id],
        )
        .await?;
    Ok(case_id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedMessageLine {
    pub message_id: i32,
    /// `false` for the reported message, `true` for an earlier one.
    pub is_context: bool,
    pub from_user_id: Option<i32>,
    pub from_username: Option<String>,
    pub subject: String,
    pub body: String,
    pub sent_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedConversation {
    pub case_id: i64,
    pub universe_id: i64,
    pub accused_id: Option<i32>,
    /// Oldest first. Empty once the messages were deleted by erasure or retention.
    pub messages: Vec<ReportedMessageLine>,
}

/// The only way for staff to read a message (MSG-006): the reported one and its
/// context, by the number of the case. The caller has checked the staff member's
/// permission. Who opened it is recorded in the same transaction, so nothing may
/// be shown unless that commits. `NotFound` for cases about anything else.
pub async fn open_reported_message(
    transaction: &Transaction<'_>,
    case_id: i64,
    staff_id: i32,
) -> MessagingResult<ReportedConversation> {
    let case = transaction
        .query_opt(
            "SELECT universe_id, accused_id FROM moderation_cases
             WHERE id = $1 AND subject_kind IN ('private_message', 'alliance_circular')",
            &[&case_id],
        )
        .await?
        .ok_or(MessagingError::NotFound("Case"))?;
    transaction
        .execute(
            "INSERT INTO moderation_case_openings (case_id, opened_by) VALUES ($1, $2)",
            &[&case_id, &staff_id],
        )
        .await?;
    // Each reporter of a circular adds their own copy of it; one is enough to read.
    let messages = transaction
        .query(
            "SELECT message.id, item.is_context, message.from_user_id,
                    COALESCE(item.evidence_subject,message.subject) AS subject,
                    COALESCE(item.evidence_content,message.content) AS content, sender.username,
                    to_char(message.sent_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
                        AS sent_at
             FROM moderation_case_messages AS item
             JOIN messages AS message ON message.id = item.message_id
             LEFT JOIN users AS sender ON sender.id = message.from_user_id
             WHERE item.case_id = $1
               AND (item.is_context OR item.message_id = (
                   SELECT MIN(message_id) FROM moderation_case_messages
                   WHERE case_id = $1 AND NOT is_context))
             ORDER BY message.sent_at, message.id",
            &[&case_id],
        )
        .await?
        .iter()
        .map(|row| ReportedMessageLine {
            message_id: row.get("id"),
            is_context: row.get("is_context"),
            from_user_id: row.get("from_user_id"),
            from_username: row.get("username"),
            subject: row.get("subject"),
            body: row.get("content"),
            sent_at: row.get("sent_at"),
        })
        .collect();
    Ok(ReportedConversation {
        case_id,
        universe_id: case.get("universe_id"),
        accused_id: case.get("accused_id"),
        messages,
    })
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn ensure_delivery(
    transaction: &Transaction<'_>,
    sender_id: i32,
    recipient_id: i32,
) -> MessagingResult<()> {
    if player_has_blocked(transaction, sender_id, recipient_id, BlockArea::Messages).await? {
        return Err(MessagingError::BlockedByYou);
    }
    // Use the ordinary delivery refusal so a stranger cannot probe another
    // player's inbox settings. Only player mail passes through this path.
    let allowed: bool = transaction
            .query_one(
                "SELECT CASE COALESCE((SELECT dm_privacy FROM theme_preferences WHERE user_id = $1), 'everyone')
                    WHEN 'everyone' THEN TRUE
                    WHEN 'alliance' THEN EXISTS (
                        SELECT 1 FROM alliance_members a JOIN alliance_members b USING (alliance_id)
                        WHERE a.user_id = $1 AND b.user_id = $2
                    )
                    ELSE FALSE END",
                &[&recipient_id, &sender_id],
            )
            .await?
            .get(0);
    if !allowed
        || player_has_blocked(transaction, recipient_id, sender_id, BlockArea::Messages).await?
    {
        return Err(MessagingError::Undeliverable);
    }
    Ok(())
}

/// Locks the acting account and returns its universe. Not `FOR UPDATE`: others may
/// be writing to this player at the same moment.
async fn lock_player(transaction: &Transaction<'_>, user_id: i32) -> MessagingResult<i64> {
    let row = transaction
        .query_opt(
            "SELECT universe_id, privacy_restriction_active FROM users
             WHERE id = $1 AND privacy_erased_at IS NULL FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?
        .ok_or(MessagingError::NotFound("Player"))?;
    if row.get("privacy_restriction_active") {
        return Err(MessagingError::Restricted);
    }
    Ok(row.get("universe_id"))
}

/// SEC-009. The caller holds the lock on the sender. Deleted messages count too,
/// as their rows stay. The time is that of the statement, which begins after the
/// lock was granted; unlike the clock, PostgreSQL can look it up in the index.
async fn ensure_send_limit(transaction: &Transaction<'_>, sender_id: i32) -> MessagingResult<()> {
    let limit = send_limit(transaction).await?;
    let wait = transaction
        .query_opt(
            "SELECT GREATEST(1, seconds_left(sent_at, $2::BIGINT)) AS wait
             FROM messages
             WHERE from_user_id = $1 AND message_type = 'player_message'
               AND sent_at > statement_timestamp() - $2::BIGINT * INTERVAL '1 second'
             ORDER BY sent_at DESC OFFSET $3 LIMIT 1",
            &[&sender_id, &SEND_WINDOW_SECONDS, &(limit - 1)],
        )
        .await?;
    match wait {
        Some(row) => Err(MessagingError::RateLimited {
            retry_after_seconds: row.get("wait"),
        }),
        None => Ok(()),
    }
}

async fn send_limit<C>(client: &C) -> MessagingResult<i64>
where
    C: GenericClient + Sync,
{
    client
        .query_opt(
            "SELECT current_value FROM config_parameters
             WHERE parameter_key = 'messages.per_minute'",
            &[],
        )
        .await?
        .and_then(|row| row.get::<_, Option<String>>("current_value"))
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|limit| *limit > 0)
        .ok_or_else(|| {
            MessagingError::Database("setting messages.per_minute is missing or malformed".into())
        })
}

fn send_fingerprint(
    recipient: &str,
    subject: &str,
    body: &str,
    expected_id: Option<i32>,
) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in [recipient.to_lowercase().as_str(), subject, body] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    if let Some(id) = expected_id {
        hash.update(id.to_be_bytes());
    }
    hash.finalize().into()
}

fn kind_of(row: &Row) -> MessagingResult<MessageKind> {
    let stored = row.get::<_, &str>("message_type");
    MessageKind::of_stored_type(stored)
        .ok_or_else(|| MessagingError::Database(format!("unknown message type {stored}")))
}

fn message_row(row: &Row) -> MessagingResult<MessageRow> {
    Ok(MessageRow {
        id: row.get("id"),
        kind: kind_of(row)?,
        sent_by_reader: row.get("sent_by_reader"),
        other: row
            .get::<_, Option<i32>>("other_id")
            .map(|user_id| MessageParty {
                user_id,
                username: row.get("other_name"),
            }),
        subject: row.get("subject"),
        body: None,
        unread: row.get("unread"),
        sent_at: row.get("sent_at"),
        edited_at: row.get("edited_at"),
        staff_badge: row.get("staff_badge"),
        alliance_tag: row.get("alliance_tag"),
        report: row
            .get::<_, Option<i32>>("report_id")
            .map(|report_id| MessageReportRef {
                kind: match row.get("report_kind") {
                    "battle" => MessageReportKind::Battle,
                    "missiles" => MessageReportKind::Missiles,
                    _ => MessageReportKind::Espionage,
                },
                report_id,
                galaxy: row.get("galaxy"),
                system: row.get("system"),
                position: row.get("position"),
                role: row.get("role"),
                winner: row.get("winner"),
                outcome: row.get("outcome"),
            }),
    })
}
