//! Player notifications and notification preferences.
//!
//! [`notify`] is the only way to create a notification. It runs inside the
//! caller's transaction, applies the player's preferences, and refuses types
//! that are not in `notification_types`.

use std::fmt;

use tokio_postgres::error::SqlState;
use tokio_postgres::types::Json;
use tokio_postgres::{Row, Transaction};

use crate::{Database, DbResult};

const TITLE_MAX_CHARS: usize = 200;
const MESSAGE_MAX_CHARS: usize = 4_000;
const REFERENCE_TYPE_MAX_CHARS: usize = 30;

#[derive(Debug, Clone, PartialEq)]
pub struct NotificationRow {
    pub id: i32,
    pub user_id: i32,
    pub type_name: String,
    pub category: String,
    /// Only what a person has written, and notices from before step 293. For all
    /// others the reader's page writes the text from `metadata`.
    pub title: Option<String>,
    pub message: Option<String>,
    pub priority: i32,
    pub is_read: bool,
    pub reference_type: Option<String>,
    pub reference_id: Option<i32>,
    pub metadata: Option<serde_json::Value>,
    pub created_at_unix: i64,
    pub read_at_unix: Option<i64>,
}

/// What a notification can tell (NOT-008). The site has a text for each of them in
/// every language, `social.notice.<event>`; a test compares the two.
pub const NOTICE_EVENTS: &[&str] = &[
    "account_banned",
    "account_unbanned",
    "account_viewed",
    "achievement_unlocked",
    "alliance_renamed",
    "ally_holding",
    "appeal_accepted",
    "appeal_rejected",
    "application_accepted",
    "application_received",
    "application_refused",
    "attack_turned_back",
    "building_adjusted",
    "building_cancelled",
    "building_complete",
    "building_queued",
    "chat_mention",
    "chat_muted",
    "chat_unmuted",
    "circular",
    "colony_founded",
    "colony_refused",
    "combat_report",
    "dark_matter_adjusted",
    "delivery_received",
    "disbanded",
    "espionage_detected",
    "espionage_probes_lost",
    "espionage_report",
    "expedition_result",
    "fleet_deployed",
    "fleet_recalled",
    "fleet_returned",
    "founder_changed",
    "gift_accepted",
    "gift_declined",
    "gift_expired",
    "gift_received",
    "harvest_collected",
    "harvest_empty",
    "hold_extended",
    "incoming_attack",
    "incoming_missiles",
    "invitation_accepted",
    "invited",
    "joint_attack_invitation",
    "kicked",
    "listing_accepted",
    "listing_cancelled",
    "listing_expired",
    "missile_report",
    "missiles_lost",
    "missiles_without_effect",
    "mission_not_completed",
    "mission_turned_back",
    "order_changed",
    "order_failed",
    "order_not_started",
    "order_refunded",
    "order_reviewed",
    "pact_ended",
    "pact_proposed",
    "pact_started",
    "peace_proposed",
    "planet_adjusted",
    "planet_moved",
    "planets_relocated",
    "player_friend_request",
    "player_war",
    "private_message",
    "proposal_refused",
    "purchase_receipt",
    "rank_changed",
    "report_decided",
    "research_adjusted",
    "research_complete",
    "resources_adjusted",
    "season_reward",
    "shipyard_complete",
    "shop_granted",
    "shop_refund",
    "storage_full",
    "storage_near_full",
    "target_moon_gone",
    "trade_completed",
    "trade_delivery_received",
    "trade_delivery_returned",
    "transport_arrived",
    "treasury_deposit_delivered",
    "treasury_deposit_refused",
    "treasury_paid_out",
    "treasury_withdrawal_collected",
    "treasury_withdrawal_refused",
    "units_adjusted",
    "verification_reminder",
    "war_declared",
    "war_ended",
    "warning",
];

/// A notification to be created. Build it with [`NotificationInput::of`] and set
/// the optional fields with struct update syntax.
#[derive(Debug, Clone)]
pub struct NotificationInput<'a> {
    pub user_id: i32,
    /// `notification_types.type_name`, for example `fleet_returned`.
    pub type_name: &'a str,
    /// Title and message, only for what a person has written.
    pub written: Option<(&'a str, &'a str)>,
    /// 1 to 5. `None` uses the default of the type.
    pub priority: Option<i32>,
    /// What the notification is about, for example `("fleet", 17)`.
    pub reference: Option<(&'a str, i32)>,
    /// `event`, one of [`NOTICE_EVENTS`], and its values. Never the name of
    /// another player: it would outlive the erasure of that account.
    pub metadata: Option<serde_json::Value>,
}

impl<'a> NotificationInput<'a> {
    /// Something that happened in the game. `metadata` has to name the event.
    pub fn of(user_id: i32, type_name: &'a str) -> Self {
        Self {
            user_id,
            type_name,
            written: None,
            priority: None,
            reference: None,
            metadata: None,
        }
    }

    /// Words of a person, such as an announcement. They are shown as they are, in
    /// the language they were written in.
    pub fn new(user_id: i32, type_name: &'a str, title: &'a str, message: &'a str) -> Self {
        Self {
            written: Some((title, message)),
            ..Self::of(user_id, type_name)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NotifyOutcome {
    Stored(NotificationRow),
    /// The player, or an administrator for everyone, has switched the type off,
    /// or its priority is below the player's threshold. Not an error.
    Suppressed,
}

#[derive(Debug)]
pub enum NotifyError {
    /// The type is not in `notification_types`. The transaction stays usable.
    UnknownType(String),
    /// The transaction stays usable.
    UnknownUser(i32),
    /// The transaction stays usable.
    Invalid(&'static str),
    /// A statement failed, so the transaction must be rolled back.
    Database(tokio_postgres::Error),
}

impl NotifyError {
    /// The whole transaction may succeed when it is run again.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Database(error) if matches!(
            error.code(),
            Some(&SqlState::T_R_DEADLOCK_DETECTED | &SqlState::T_R_SERIALIZATION_FAILURE)
        ))
    }
}

impl fmt::Display for NotifyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownType(name) => write!(formatter, "unknown notification type: {name}"),
            Self::UnknownUser(id) => write!(formatter, "notification for unknown user {id}"),
            Self::Invalid(reason) => write!(formatter, "invalid notification: {reason}"),
            Self::Database(error) => write!(formatter, "notification database error: {error}"),
        }
    }
}

impl std::error::Error for NotifyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            _ => None,
        }
    }
}

impl From<tokio_postgres::Error> for NotifyError {
    fn from(error: tokio_postgres::Error) -> Self {
        Self::Database(error)
    }
}

/// Create a notification as part of the caller's transaction: it becomes
/// visible when that commits and disappears when it rolls back.
///
/// Also queues the email and SMS the player asked for. A type that is off in
/// game but on for email or SMS is stored read and archived, because the
/// message is written from the stored row; the outcome is then `Suppressed`.
pub async fn notify(
    transaction: &Transaction<'_>,
    input: &NotificationInput<'_>,
) -> Result<NotifyOutcome, NotifyError> {
    validate(input)?;
    let Some(setting) = transaction
        .query_opt(
            "SELECT types.id, types.default_priority,
                    COALESCE(types.is_active, TRUE) AS is_active,
                    types.is_mandatory,
                    COALESCE(preferences.enabled,
                        notification_in_app(notification_default_preset($1), types.type_name,
                                            types.category, types.is_mandatory)) AS enabled,
                    COALESCE(preferences.min_priority, 1) AS min_priority,
                    types.outbound_category,
                    types.email_allowed AND COALESCE(preferences.email_enabled, FALSE)
                        AS by_email,
                    types.sms_allowed AND COALESCE(preferences.sms_enabled, FALSE) AS by_sms,
                    EXISTS (SELECT 1 FROM users WHERE users.id = $1) AS user_exists
             FROM notification_types AS types
             LEFT JOIN notification_preferences AS preferences
                    ON preferences.notification_type_id = types.id
                   AND preferences.user_id = $1
             WHERE types.type_name = $2",
            &[&input.user_id, &input.type_name],
        )
        .await?
    else {
        return Err(NotifyError::UnknownType(input.type_name.to_string()));
    };
    if !setting.get::<_, bool>("user_exists") {
        return Err(NotifyError::UnknownUser(input.user_id));
    }
    let priority = input
        .priority
        .or_else(|| setting.get::<_, Option<i32>>("default_priority"))
        .unwrap_or(1);
    let considered =
        setting.get::<_, bool>("is_active") && priority >= setting.get::<_, i32>("min_priority");
    let in_game =
        considered && setting.get::<_, bool>("enabled") || setting.get::<_, bool>("is_mandatory");
    // Profile declarations follow private-message in-game preferences only.
    let category = match input.metadata.as_ref().and_then(|m| m["event"].as_str()) {
        Some("player_friend_request" | "player_war") => None,
        _ => setting.get::<_, Option<String>>("outbound_category"),
    };
    // A receipt is always sent. Everything else needs the player's choice.
    let by_email = match category.as_deref() {
        Some("transactional") => true,
        Some(_) => considered && setting.get::<_, bool>("by_email"),
        None => false,
    };
    let by_sms = category.is_some() && considered && setting.get::<_, bool>("by_sms");
    if !in_game && !by_email && !by_sms {
        return Ok(NotifyOutcome::Suppressed);
    }

    let (reference_type, reference_id) = input.reference.unzip();
    let row = transaction
        .query_one(
            "WITH stored AS (
                INSERT INTO notifications
                    (user_id, notification_type_id, title, message, priority,
                     reference_type, reference_id, metadata,
                     is_read, read_at, is_archived, archived_at, delivery_only)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                        NOT $9, CASE WHEN NOT $9 THEN now() END,
                        NOT $9, CASE WHEN NOT $9 THEN now() END, NOT $9)
                RETURNING *
             )
             SELECT stored.id, stored.user_id, types.type_name, types.category,
                    stored.title, stored.message, stored.priority, stored.is_read,
                    stored.reference_type, stored.reference_id, stored.metadata,
                    EXTRACT(EPOCH FROM stored.created_at::TIMESTAMPTZ)::BIGINT AS created_at_unix,
                    EXTRACT(EPOCH FROM stored.read_at::TIMESTAMPTZ)::BIGINT AS read_at_unix
             FROM stored
             JOIN notification_types AS types ON types.id = stored.notification_type_id",
            &[
                &input.user_id,
                &setting.get::<_, i32>("id"),
                &input.written.map(|(title, _)| title.trim()),
                &input.written.map(|(_, message)| message.trim()),
                &priority,
                &reference_type,
                &reference_id,
                &input.metadata.as_ref().map(Json),
                &in_game,
            ],
        )
        .await?;
    // Email and SMS
    if by_email || by_sms {
        let category = category.unwrap_or_default();
        queue_notice(transaction, row.get("id"), &category, by_email, by_sms).await?;
    }
    Ok(if in_game {
        NotifyOutcome::Stored(map_notification_row(&row))
    } else {
        NotifyOutcome::Suppressed
    })
}

/// Adds the outbox rows for a stored notification. What caused the
/// notification matters more than its email, so a failure is logged and undone
/// without ending the caller's transaction. The rows are new and unique to the
/// notification, so this never waits for another transaction.
async fn queue_notice(
    transaction: &Transaction<'_>,
    notification_id: i32,
    category: &str,
    by_email: bool,
    by_sms: bool,
) -> Result<(), NotifyError> {
    transaction.batch_execute("SAVEPOINT queue_notice").await?;
    let queued = transaction
        .execute(
            "WITH queued AS (
                INSERT INTO communication_outbox (
                    universe_id, user_id, channel, category, template_key,
                    payload_identity, idempotency_key, notice_type, expires_at
                )
                SELECT users.universe_id, users.id, wanted.channel, $2,
                       CASE $2 WHEN 'transactional' THEN 'receipt' ELSE 'notice' END,
                       'game_event:' || entry.id,
                       'notice.' || wanted.channel || '.' || entry.id,
                       types.type_name,
                       CASE WHEN $2 = 'transactional' THEN now() + interval '7 days'
                            WHEN jsonb_typeof(entry.metadata -> 'arrivesAt') = 'number'
                            THEN LEAST(to_timestamp((entry.metadata ->> 'arrivesAt')::DOUBLE PRECISION),
                                       now() + interval '24 hours')
                            ELSE now() + interval '24 hours' END
                FROM notifications AS entry
                JOIN notification_types AS types ON types.id = entry.notification_type_id
                JOIN users ON users.id = entry.user_id
                CROSS JOIN (VALUES ('email', $3::BOOLEAN), ('sms', $4::BOOLEAN))
                    AS wanted (channel, yes)
                WHERE entry.id = $1 AND wanted.yes AND users.universe_id IS NOT NULL
                RETURNING id, universe_id, channel, category, state, attempts
             )
             INSERT INTO communication_outbox_events (
                outbox_id, universe_id, channel, category, event_type, state, attempt,
                actor_subject_hmac
             ) SELECT id, universe_id, channel, category, 'enqueued', state, attempts,
                      sha256('service:notifications'::BYTEA)
               FROM queued",
            &[&notification_id, &category, &by_email, &by_sms],
        )
        .await;
    if let Err(error) = queued {
        let code = error.code().map_or("none", SqlState::code);
        tracing::error!(notification_id, code, "email or SMS was not queued");
        transaction
            .batch_execute("ROLLBACK TO SAVEPOINT queue_notice")
            .await?;
    }
    transaction
        .batch_execute("RELEASE SAVEPOINT queue_notice")
        .await?;
    Ok(())
}

fn validate(input: &NotificationInput<'_>) -> Result<(), NotifyError> {
    if let Some((title, message)) = input.written {
        let (title, message) = (title.trim(), message.trim());
        if title.is_empty() || title.chars().count() > TITLE_MAX_CHARS {
            return Err(NotifyError::Invalid("title must have 1 to 200 characters"));
        }
        if message.is_empty() || message.chars().count() > MESSAGE_MAX_CHARS {
            return Err(NotifyError::Invalid(
                "message must have 1 to 4000 characters",
            ));
        }
        if title.contains('\0') || message.contains('\0') {
            return Err(NotifyError::Invalid("text contains a null character"));
        }
    } else if !input
        .metadata
        .as_ref()
        .and_then(|facts| facts["event"].as_str())
        .is_some_and(|event| NOTICE_EVENTS.contains(&event))
    {
        return Err(NotifyError::Invalid("the event has no text"));
    }
    if input
        .priority
        .is_some_and(|priority| !(1..=5).contains(&priority))
    {
        return Err(NotifyError::Invalid("priority must be 1 to 5"));
    }
    if input
        .reference
        .is_some_and(|(kind, _)| kind.is_empty() || kind.chars().count() > REFERENCE_TYPE_MAX_CHARS)
    {
        return Err(NotifyError::Invalid(
            "reference type must have 1 to 30 characters",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkReadOutcome {
    Marked,
    /// It was read before, perhaps in another window. Nothing changed.
    AlreadyRead,
    NotFound,
}

pub(crate) const PRESETS: [&str; 5] = ["standard", "essentials", "balanced", "everything", "quiet"];

/// One notification type with the settings that apply to a player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationPreferenceRow {
    pub inherited: bool,
    pub default_preset: String,
    pub type_name: String,
    pub category: String,
    pub description: Option<String>,
    /// Cannot be switched off in game.
    pub mandatory: bool,
    pub in_app: bool,
    pub sound: bool,
    pub browser: bool,
    pub email: bool,
    pub sms: bool,
    pub min_priority: i32,
}

/// Fields that are `None` keep their value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NotificationPreferenceChange {
    pub in_app: Option<bool>,
    pub sound: Option<bool>,
    pub browser: Option<bool>,
    pub email: Option<bool>,
    pub sms: Option<bool>,
    pub min_priority: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationPreferenceError {
    UnknownType,
    /// Security and privacy notices always appear in game.
    Mandatory,
    Invalid(&'static str),
    Database(String),
}

impl fmt::Display for NotificationPreferenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownType => formatter.write_str("unknown notification type"),
            Self::Mandatory => formatter.write_str("this notification type cannot be switched off"),
            Self::Invalid(reason) => write!(formatter, "invalid preference: {reason}"),
            Self::Database(error) => write!(formatter, "preference database error: {error}"),
        }
    }
}

impl std::error::Error for NotificationPreferenceError {}

impl Database {
    /// [`notify`] in a transaction of its own, for callers with nothing else to
    /// save.
    pub async fn create_notification(
        &self,
        input: &NotificationInput<'_>,
    ) -> Result<NotifyOutcome, NotificationCreateError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| NotificationCreateError::Unavailable(error.to_string()))?;
        let transaction = client.transaction().await.map_err(NotifyError::from)?;
        let outcome = notify(&transaction, input).await?;
        transaction.commit().await.map_err(NotifyError::from)?;
        Ok(outcome)
    }

    pub async fn list_notifications(
        &self,
        user_id: i32,
        unread_only: bool,
        limit: i64,
    ) -> DbResult<Vec<NotificationRow>> {
        Ok(self
            .notifications_before(user_id, unread_only, limit, None)
            .await?
            .into_iter()
            .map(|(row, _)| row)
            .collect())
    }

    /// Keep the full database precision for paging. The client-visible time
    /// rounds to seconds and many notices can share the same timestamp.
    pub async fn notifications_before(
        &self,
        user_id: i32,
        unread_only: bool,
        limit: i64,
        before: Option<(i64, i32)>,
    ) -> DbResult<Vec<(NotificationRow, i64)>> {
        self.search_notifications_before(user_id, unread_only, limit, before, false, None)
            .await
    }

    /// The folder, literal substring and cursor all apply before the page limit.
    /// Delivery-only rows back email/SMS jobs and never appear in either folder.
    pub async fn search_notifications_before(
        &self,
        user_id: i32,
        unread_only: bool,
        limit: i64,
        before: Option<(i64, i32)>,
        archived: bool,
        search: Option<&str>,
    ) -> DbResult<Vec<(NotificationRow, i64)>> {
        let search = search.map(str::trim).filter(|text| !text.is_empty());
        let (micros, id) = before.unzip();
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT entries.id, entries.user_id, types.type_name, types.category,
                        (EXTRACT(EPOCH FROM entries.created_at) * 1000000)::BIGINT AS sort_micros,
                        entries.title, entries.message,
                        COALESCE(entries.priority, 1) AS priority,
                        COALESCE(entries.is_read, FALSE) AS is_read,
                        entries.reference_type, entries.reference_id, entries.metadata,
                        EXTRACT(EPOCH FROM entries.created_at::TIMESTAMPTZ)::BIGINT
                            AS created_at_unix,
                        EXTRACT(EPOCH FROM entries.read_at::TIMESTAMPTZ)::BIGINT
                            AS read_at_unix
                 FROM notifications AS entries
                 JOIN notification_types AS types ON types.id = entries.notification_type_id
                 WHERE entries.user_id = $1
                   AND ($2::BOOLEAN = FALSE OR entries.is_read IS NOT TRUE)
                   AND NOT entries.delivery_only
                   AND COALESCE(entries.is_archived, FALSE) = $6
                   AND ($7::TEXT IS NULL OR strpos(lower(entries.title), lower($7)) > 0
                        OR strpos(lower(entries.message), lower($7)) > 0
                        OR strpos(lower(types.type_name), lower($7)) > 0)
                   AND (entries.expires_at IS NULL OR entries.expires_at > now())
                   AND ($4::BIGINT IS NULL OR (entries.created_at, entries.id) <
                        (TIMESTAMP 'epoch' + ($4 / 1000000) * INTERVAL '1 second'
                           + ($4 % 1000000) * INTERVAL '1 microsecond', $5::INTEGER))
                 ORDER BY entries.created_at DESC, entries.id DESC
                 LIMIT $3",
                &[
                    &user_id,
                    &unread_only,
                    &limit.clamp(1, 500),
                    &micros,
                    &id,
                    &archived,
                    &search,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .iter()
            .map(|row| (map_notification_row(row), row.get("sort_micros")))
            .collect())
    }

    pub async fn notification_unread_count(&self, user_id: i32) -> DbResult<i64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT COUNT(*)::BIGINT AS unread_count
                 FROM notifications
                 WHERE user_id = $1
                   AND is_read IS NOT TRUE
                   AND is_archived IS NOT TRUE
                   AND (expires_at IS NULL OR expires_at > now())",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.get("unread_count"))
    }

    pub async fn mark_notification_read(
        &self,
        user_id: i32,
        notification_id: i32,
    ) -> DbResult<MarkReadOutcome> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let marked = client
            .execute(
                "UPDATE notifications
                 SET is_read = TRUE, read_at = now()
                 WHERE id = $1 AND user_id = $2 AND is_read IS NOT TRUE",
                &[&notification_id, &user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        if marked > 0 {
            return Ok(MarkReadOutcome::Marked);
        }
        let exists = client
            .query_opt(
                "SELECT 1 FROM notifications WHERE id = $1 AND user_id = $2",
                &[&notification_id, &user_id],
            )
            .await
            .map_err(|error| error.to_string())?
            .is_some();
        Ok(if exists {
            MarkReadOutcome::AlreadyRead
        } else {
            MarkReadOutcome::NotFound
        })
    }

    pub async fn mark_all_notifications_read(&self, user_id: i32) -> DbResult<u64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "UPDATE notifications
                 SET is_read = TRUE, read_at = now()
                 WHERE user_id = $1 AND is_read IS NOT TRUE",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn archive_notification(&self, user_id: i32, notification_id: i32) -> DbResult<bool> {
        self.set_notification_archived(user_id, notification_id, true)
            .await
    }

    pub async fn set_notification_archived(
        &self,
        user_id: i32,
        notification_id: i32,
        archived: bool,
    ) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "UPDATE notifications
                 SET is_archived = $3,
                     archived_at = CASE WHEN $3 THEN COALESCE(archived_at, now()) END,
                     is_read = TRUE, read_at = COALESCE(read_at, now())
                 WHERE id = $1 AND user_id = $2 AND NOT delivery_only
                   AND (expires_at IS NULL OR expires_at > now())",
                &[&notification_id, &user_id, &archived],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected > 0)
    }

    /// None means absent or inaccessible. Some(false) means the mail worker
    /// still needs this receipt. Only Some(true) confirms permanent deletion.
    pub async fn delete_notification(
        &self,
        user_id: i32,
        notification_id: i32,
    ) -> DbResult<Option<bool>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let result = client
            .query_opt(
                "WITH target AS (
                    SELECT id, notification_receipt_pending(user_id, id) AS pending
                    FROM notifications
                    WHERE id = $1 AND user_id = $2 AND NOT delivery_only
                      AND (expires_at IS NULL OR expires_at > now())
                    FOR UPDATE
                 ), removed AS (
                    DELETE FROM notifications AS entry USING target
                    WHERE entry.id = target.id AND NOT target.pending RETURNING entry.id
                 )
                 SELECT EXISTS (SELECT 1 FROM removed) FROM target",
                &[&notification_id, &user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(result.map(|row| row.get(0)))
    }

    /// Delete up to `batch_size` expired notifications.
    pub async fn cleanup_expired_notifications(&self, batch_size: i64) -> DbResult<u64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "DELETE FROM notifications
                 WHERE id IN (
                    SELECT id FROM notifications
                    WHERE expires_at IS NOT NULL AND expires_at < now()
                      AND NOT notification_receipt_pending(user_id, id)
                    ORDER BY id
                    LIMIT $1
                    FOR UPDATE SKIP LOCKED
                 )",
                &[&batch_size.max(1)],
            )
            .await
            .map_err(|error| error.to_string())
    }

    /// Delete up to `batch_size` notifications archived more than `days` ago.
    pub async fn cleanup_archived_notifications_older_than_days(
        &self,
        days: i32,
        batch_size: i64,
    ) -> DbResult<u64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "DELETE FROM notifications
                 WHERE id IN (
                    SELECT id FROM notifications
                    WHERE is_archived = TRUE
                      AND archived_at < now() - make_interval(days => $1)
                      AND NOT notification_receipt_pending(user_id, id)
                    ORDER BY id
                    LIMIT $2
                    FOR UPDATE SKIP LOCKED
                 )",
                &[&days.max(1), &batch_size.max(1)],
            )
            .await
            .map_err(|error| error.to_string())
    }

    /// None reads the preferences. A patch merges only explicit fields, so a
    /// simultaneous update from another tab cannot reset unrelated choices.
    /// Ok(None) refuses an attempted opt-in while the universe blocks it.
    pub async fn browser_notifications(
        &self,
        user_id: i32,
        patch: Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, NotificationPreferenceError> {
        if let Some(input) = &patch {
            let valid = input.as_object().is_some_and(|fields| {
                !fields.is_empty()
                    && fields.iter().all(|(name, value)| match name.as_str() {
                        "enabled" | "backgroundOnly" | "showPreview" | "silent"
                        | "promptDismissed" => value.is_boolean(),
                        "minPriority" => value.as_i64().is_some_and(|v| (1..=5).contains(&v)),
                        "cooldownSeconds" => {
                            value.as_i64().is_some_and(|v| (0..=3600).contains(&v))
                        }
                        _ => false,
                    })
            });
            if !valid {
                return Err(NotificationPreferenceError::Invalid(
                    "invalid browser preferences",
                ));
            }
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| NotificationPreferenceError::Database(e.to_string()))?;
        // Use the same snapshot to gate opt-in and compute effective values.
        // Narrower server policy never overwrites the player's choices.
        let row=client.query_one(
            "WITH policy AS MATERIALIZED (
                SELECT person.id, COALESCE((SELECT jsonb_object_agg(parameter_key, current_value)
                    FROM config_parameters WHERE retired_at IS NULL AND parameter_key IN (
                        'notifications.browser_enabled', 'notifications.browser_preview_allowed',
                        'notifications.browser_prompt_enabled', 'notifications.browser_min_priority',
                        'notifications.browser_min_cooldown_seconds')), '{}'::jsonb) || world.game_settings AS rules
                FROM users person JOIN universes world ON world.id=person.universe_id WHERE person.id=$1
             ), saved AS (
                INSERT INTO theme_preferences AS prefs (user_id,browser_notifications,theme_key)
                SELECT id,$2::jsonb,COALESCE((SELECT NULLIF(current_value, '') FROM config_parameters
                    WHERE parameter_key = 'branding.theme' AND retired_at IS NULL), 'command') FROM policy WHERE $2::jsonb IS NOT NULL AND
                   (NOT ($2::jsonb @> jsonb_build_object('enabled',true)) OR rules->>'notifications.browser_enabled'='true')
                ON CONFLICT (user_id) DO UPDATE SET
                    browser_notifications=prefs.browser_notifications || EXCLUDED.browser_notifications,
                    updated_at=now()
                RETURNING browser_notifications
             )
             SELECT COALESCE(saved.browser_notifications, prefs.browser_notifications, '{}'::jsonb),
                    COALESCE(rules->>'notifications.browser_enabled'='true',false),
                    COALESCE(rules->>'notifications.browser_preview_allowed'='true',false),
                    COALESCE(rules->>'notifications.browser_prompt_enabled'='true',false),
                    COALESCE((rules->>'notifications.browser_min_priority')::int,1),
                    COALESCE((rules->>'notifications.browser_min_cooldown_seconds')::int,0),
                    saved.browser_notifications IS NOT NULL
             FROM policy LEFT JOIN saved ON TRUE LEFT JOIN theme_preferences prefs ON prefs.user_id=policy.id",
             &[&user_id,&patch]).await.map_err(|e| NotificationPreferenceError::Database(e.to_string()))?;
        if patch.is_some() && !row.get::<_, bool>(6) {
            return Ok(None);
        }
        let values: serde_json::Value = row.get(0);
        let allowed: bool = row.get(1);
        let preview = allowed && row.get::<_, bool>(2);
        let prompt = allowed && row.get::<_, bool>(3);
        let priority = row.get::<_, i32>(4) as i64;
        let cooldown = row.get::<_, i32>(5) as i64;
        Ok(Some(serde_json::json!({
            "allowed":allowed,
            "enabled":allowed && values["enabled"] == true,
            "backgroundOnly":values["backgroundOnly"] != false,
            "previewAllowed":preview,
            "showPreview":preview && values["showPreview"] == true,
            "silent":values["silent"] != false,
            "minPriority":priority.max(values["minPriority"].as_i64().unwrap_or(1)),
            "priorityFloor":priority,
            "cooldownSeconds":cooldown.max(values["cooldownSeconds"].as_i64().unwrap_or(0)),
            "minCooldownSeconds":cooldown,
            "promptAllowed":prompt,
            "promptDismissed":values["promptDismissed"] == true,
        })))
    }

    /// Every active type, with the defaults where the player changed nothing.
    pub async fn list_notification_preferences(
        &self,
        user_id: i32,
    ) -> DbResult<Vec<NotificationPreferenceRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "SELECT types.type_name, types.category, types.description, types.is_mandatory,
                        defaults.preset AS default_preset,
                        preferences.enabled IS NULL AND preferences.sound_enabled IS NULL AS inherited,
                        types.is_mandatory OR COALESCE(preferences.enabled,
                            notification_in_app(defaults.preset, types.type_name,
                                                types.category, types.is_mandatory)) AS enabled,
                        COALESCE(preferences.sound_enabled,
                            notification_sound(defaults.preset, types.type_name)) AS sound_enabled,
                        COALESCE(preferences.desktop_enabled, FALSE) AS desktop_enabled,
                        COALESCE(preferences.email_enabled, FALSE) AS email_enabled,
                        COALESCE(preferences.sms_enabled, FALSE) AS sms_enabled,
                        COALESCE(preferences.min_priority, 1) AS min_priority
                 FROM notification_types AS types
                 CROSS JOIN notification_default_preset($1) AS defaults(preset)
                 LEFT JOIN notification_preferences AS preferences
                        ON preferences.notification_type_id = types.id
                       AND preferences.user_id = $1
                 WHERE types.is_active IS NOT FALSE OR types.is_mandatory
                 ORDER BY types.category, types.id",
                &[&user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.iter().map(map_notification_preference_row).collect())
    }

    /// Only the selected channel changes, including when a preference row is new.
    pub async fn set_notification_channel(
        &self,
        user_id: i32,
        channel: &str,
        enabled: bool,
    ) -> Result<(), NotificationPreferenceError> {
        self.set_notification_channel_for(user_id, channel, enabled, None)
            .await
    }

    pub async fn set_notification_channel_for(
        &self,
        user_id: i32,
        channel: &str,
        enabled: bool,
        types: Option<&[String]>,
    ) -> Result<(), NotificationPreferenceError> {
        let column = match channel {
            "inApp" => "enabled",
            "sound" => "sound_enabled",
            "browser" => "desktop_enabled",
            "email" => "email_enabled",
            "sms" => "sms_enabled",
            _ => {
                return Err(NotificationPreferenceError::Invalid(
                    "unknown notification preset",
                ))
            }
        };
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| NotificationPreferenceError::Database(e.to_string()))?;
        client.execute(&format!("INSERT INTO notification_preferences
            (user_id,notification_type_id,enabled,sound_enabled,desktop_enabled,email_enabled,sms_enabled)
            SELECT $1,id, CASE WHEN $2='inApp' THEN $3::boolean END, CASE WHEN $2='sound' THEN $3::boolean END,
              $2='browser' AND $3, $2='email' AND $3, $2='sms' AND $3
            FROM notification_types WHERE ($2<>'inApp' OR NOT is_mandatory) AND ($4::text[] IS NULL OR type_name=ANY($4)) ORDER BY id
            ON CONFLICT (user_id,notification_type_id) DO UPDATE SET {column}=EXCLUDED.{column},updated_at=now()"),
            &[&user_id,&channel,&enabled,&types]).await.map_err(|e|NotificationPreferenceError::Database(e.to_string()))?;
        Ok(())
    }

    /// One statement replaces only the two in-game channels. Clearing them
    /// resumes live inheritance, including after an administrator changes policy.
    pub async fn apply_notification_preset(
        &self,
        user_id: i32,
        preset: &str,
    ) -> Result<(), NotificationPreferenceError> {
        if preset != "default" && !PRESETS.contains(&preset) {
            return Err(NotificationPreferenceError::Invalid(
                "unknown notification preset",
            ));
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| NotificationPreferenceError::Database(error.to_string()))?;
        client
            .execute(
                "INSERT INTO notification_preferences
                 (user_id, notification_type_id, enabled, sound_enabled)
             SELECT $1, id,
                    CASE WHEN $2::TEXT <> 'default'
                         THEN notification_in_app($2, type_name, category, is_mandatory) END,
                    CASE WHEN $2::TEXT <> 'default' THEN notification_sound($2, type_name) END
             FROM notification_types ORDER BY id
             ON CONFLICT (user_id, notification_type_id) DO UPDATE SET
                 enabled = EXCLUDED.enabled, sound_enabled = EXCLUDED.sound_enabled,
                 updated_at = now()",
                &[&user_id, &preset],
            )
            .await
            .map_err(|error| NotificationPreferenceError::Database(error.to_string()))?;
        Ok(())
    }

    pub async fn update_notification_preference(
        &self,
        user_id: i32,
        type_name: &str,
        change: NotificationPreferenceChange,
    ) -> Result<NotificationPreferenceRow, NotificationPreferenceError> {
        if change
            .min_priority
            .is_some_and(|priority| !(1..=5).contains(&priority))
        {
            return Err(NotificationPreferenceError::Invalid(
                "minimum priority must be 1 to 5",
            ));
        }
        let failed =
            |error: tokio_postgres::Error| NotificationPreferenceError::Database(error.to_string());
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| NotificationPreferenceError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(failed)?;
        let mandatory = transaction
            .query_opt(
                "SELECT is_mandatory FROM notification_types WHERE type_name = $1",
                &[&type_name],
            )
            .await
            .map_err(failed)?
            .ok_or(NotificationPreferenceError::UnknownType)?
            .get::<_, bool>("is_mandatory");
        if mandatory && change.in_app == Some(false) {
            return Err(NotificationPreferenceError::Mandatory);
        }
        let row = transaction
            .query_one(
                "WITH saved AS (
                    INSERT INTO notification_preferences AS current
                        (user_id, notification_type_id, enabled, sound_enabled,
                         desktop_enabled, email_enabled, sms_enabled, min_priority)
                    SELECT $1, id, $3::BOOLEAN, $4::BOOLEAN,
                           COALESCE($5::BOOLEAN, FALSE), COALESCE($6::BOOLEAN, FALSE),
                           COALESCE($7::BOOLEAN, FALSE), COALESCE($8::INTEGER, 1)
                    FROM notification_types WHERE type_name = $2
                    ON CONFLICT (user_id, notification_type_id) DO UPDATE SET
                        enabled = COALESCE($3::BOOLEAN, current.enabled),
                        sound_enabled = COALESCE($4::BOOLEAN, current.sound_enabled),
                        desktop_enabled = COALESCE($5::BOOLEAN, current.desktop_enabled),
                        email_enabled = COALESCE($6::BOOLEAN, current.email_enabled),
                        sms_enabled = COALESCE($7::BOOLEAN, current.sms_enabled),
                        min_priority = COALESCE($8::INTEGER, current.min_priority),
                        updated_at = now()
                    RETURNING *
                 )
                 SELECT types.type_name, types.category, types.description, types.is_mandatory,
                        defaults.preset AS default_preset,
                        saved.enabled IS NULL AND saved.sound_enabled IS NULL AS inherited,
                        types.is_mandatory OR COALESCE(saved.enabled,
                            notification_in_app(defaults.preset, types.type_name,
                                                types.category, types.is_mandatory)) AS enabled,
                        COALESCE(saved.sound_enabled,
                            notification_sound(defaults.preset, types.type_name)) AS sound_enabled,
                        COALESCE(saved.desktop_enabled, FALSE) AS desktop_enabled,
                        saved.email_enabled, saved.sms_enabled,
                        COALESCE(saved.min_priority, 1) AS min_priority
                 FROM saved
                 CROSS JOIN notification_default_preset($1) AS defaults(preset)
                 JOIN notification_types AS types ON types.id = saved.notification_type_id",
                &[
                    &user_id,
                    &type_name,
                    &change.in_app,
                    &change.sound,
                    &change.browser,
                    &change.email,
                    &change.sms,
                    &change.min_priority,
                ],
            )
            .await
            .map_err(failed)?;
        // Switching a type on for a channel is the consent to use the channel
        // (PRV-016). Withdrawing it there or by the link in a message ends all
        // types at once, until the player switches one on again.
        for (channel, chosen) in [("email", change.email), ("sms", change.sms)] {
            if chosen == Some(true) {
                consent_to_channel(&transaction, user_id, channel)
                    .await
                    .map_err(failed)?;
            }
        }
        transaction.commit().await.map_err(failed)?;
        Ok(map_notification_preference_row(&row))
    }
}

/// Records that the player wants game notices on a channel, with the audit
/// trail of the privacy triggers.
pub(crate) async fn consent_to_channel(
    transaction: &Transaction<'_>,
    user_id: i32,
    channel: &str,
) -> Result<(), tokio_postgres::Error> {
    transaction
        .execute(
            "SELECT set_config('app.privacy_actor_type', 'user', TRUE),
                    set_config('app.privacy_actor_user_id', $1::INTEGER::TEXT, TRUE)",
            &[&user_id],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO privacy_communication_preferences AS current
                (universe_id, user_id, channel, category, enabled)
             SELECT universe_id, id, $2, 'gameplay_digest', TRUE
             FROM users WHERE id = $1 AND universe_id IS NOT NULL
             ON CONFLICT (universe_id, user_id, channel, category) DO UPDATE
             SET enabled = TRUE WHERE NOT current.enabled",
            &[&user_id, &channel],
        )
        .await?;
    Ok(())
}

/// Why [`Database::create_notification`] stored nothing.
#[derive(Debug)]
pub enum NotificationCreateError {
    /// No connection to the database.
    Unavailable(String),
    Notify(NotifyError),
}

impl From<NotifyError> for NotificationCreateError {
    fn from(error: NotifyError) -> Self {
        Self::Notify(error)
    }
}

impl fmt::Display for NotificationCreateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(error) => write!(formatter, "database unavailable: {error}"),
            Self::Notify(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for NotificationCreateError {}

fn map_notification_row(row: &Row) -> NotificationRow {
    NotificationRow {
        id: row.get("id"),
        user_id: row.get("user_id"),
        type_name: row.get("type_name"),
        category: row.get("category"),
        title: row.get("title"),
        message: row.get("message"),
        priority: row.get("priority"),
        is_read: row.get("is_read"),
        reference_type: row.get("reference_type"),
        reference_id: row.get("reference_id"),
        metadata: row.get("metadata"),
        created_at_unix: row.get("created_at_unix"),
        read_at_unix: row.get("read_at_unix"),
    }
}

fn map_notification_preference_row(row: &Row) -> NotificationPreferenceRow {
    NotificationPreferenceRow {
        inherited: row.get("inherited"),
        default_preset: row.get("default_preset"),
        type_name: row.get("type_name"),
        category: row.get("category"),
        description: row.get("description"),
        mandatory: row.get("is_mandatory"),
        in_app: row.get("enabled"),
        sound: row.get("sound_enabled"),
        browser: row.get("desktop_enabled"),
        email: row.get("email_enabled"),
        sms: row.get("sms_enabled"),
        min_priority: row.get("min_priority"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;

    fn source_files(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                source_files(&path, found);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                found.push(path);
            }
        }
    }

    /// NOT-008: whoever adds an event has to give it a text in every language.
    #[test]
    fn every_event_has_a_title_in_every_language() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app-web-frontend/locales");
        for language in ["pt-PT", "en-US", "es-ES", "fr-FR", "de-DE", "it-IT"] {
            let texts = fs::read_to_string(locales.join(language).join("social.json")).unwrap();
            let texts: serde_json::Value = serde_json::from_str(&texts).unwrap();
            for event in NOTICE_EVENTS {
                assert!(
                    texts[format!("social.notice.{event}")]
                        .as_str()
                        .is_some_and(|text| !text.is_empty()),
                    "{language}: {event}"
                );
            }
        }
        assert!(NOTICE_EVENTS.is_sorted(), "the list is in order");
    }

    /// NOT-008: the game itself never stores a sentence. The announcement of a
    /// merge is written by staff.
    #[test]
    fn only_words_of_a_person_are_stored_as_text() {
        let mut files = Vec::new();
        source_files(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        assert!(files.len() > 50);
        let writers = files
            .iter()
            .filter(|path| !path.ends_with("notifications.rs"))
            .filter(|path| {
                fs::read_to_string(path)
                    .unwrap()
                    .contains("NotificationInput::new(")
            })
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(writers, ["landing.rs"]);
    }

    #[test]
    fn an_event_without_a_text_is_refused() {
        let told = |event: &str| {
            validate(&NotificationInput {
                metadata: Some(serde_json::json!({ "event": event })),
                ..NotificationInput::of(1, "fleet_returned")
            })
        };
        assert!(told("fleet_returned").is_ok());
        assert!(told("something_new").is_err());
        assert!(validate(&NotificationInput::of(1, "fleet_returned")).is_err());
    }
}
