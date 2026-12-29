//! Chat of a universe and of an alliance (CHT-001 to CHT-010), and mutes.
//!
//! Who may use a channel is asked for every action and every delivery, by the SQL
//! function `chat_channel_is_open_to`. Lines of one channel are committed in the
//! order of their times, so "everything after line n" is never incomplete.

use std::collections::BTreeMap;
use std::fmt;

use game_chat::{
    check_line, FilterAction, WordFilter, HISTORY_PAGE, MAX_HISTORY_PAGE, REPORT_CONTEXT_LINES,
};
use game_messaging::{check_command_id, ReportReason};
use sha2::{Digest, Sha256};
use tokio_postgres::error::SqlState;
use tokio_postgres::{GenericClient, Row, Transaction};

pub use game_chat::{ChatChannelKind, ChatLine};

use crate::{
    email_is_verified, file_player_report, newer_than, older_than, Database, DbResult,
    MessagingError, PlayerReport, ReportedKind,
};

/// First key of the advisory lock on a channel; the second is its id.
const CHANNEL_LOCK: i32 = 0x43_48_41_54;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatError {
    /// Unknown, or not open to this player; the caller does not learn which.
    ChannelNotFound,
    LineNotFound,
    EditExpired,
    DeleteExpired,
    Muted(ChatMute),
    /// The keyword filter refused the line. The word is not named.
    BlockedWord,
    /// The account is restricted or banned.
    Restricted,
    /// Reading is allowed before the email address is confirmed, sending is not
    /// (IDN-005).
    EmailUnverified,
    AccountTooNew(i64),
    /// The key was used for another line.
    IdempotencyConflict,
    Invalid(String),
    RateLimited {
        retry_after_seconds: i64,
    },
    /// Rolled back because of a concurrent change. The same call may succeed.
    Retryable(String),
    Database(String),
}

impl fmt::Display for ChatError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChannelNotFound => formatter.write_str("Chat channel not found"),
            Self::LineNotFound => formatter.write_str("Chat line not found"),
            Self::EditExpired => formatter.write_str("Messages can be edited for 30 minutes"),
            Self::DeleteExpired => formatter.write_str("Messages can be deleted for 5 minutes"),
            Self::Muted(_) => formatter.write_str("You are muted in this chat"),
            Self::BlockedWord => {
                formatter.write_str("The line contains a word that is not allowed here")
            }
            Self::Restricted => formatter.write_str("This account is restricted"),
            Self::AccountTooNew(seconds) => write!(formatter, "Chat unlocks in {seconds} seconds"),
            Self::EmailUnverified => {
                formatter.write_str("Confirm your email address before you write in the chat")
            }
            Self::IdempotencyConflict => {
                formatter.write_str("commandId was already used for another line")
            }
            Self::Invalid(message) => formatter.write_str(message),
            Self::RateLimited {
                retry_after_seconds,
            } => write!(
                formatter,
                "Too many at once; try again in {retry_after_seconds} seconds"
            ),
            Self::Retryable(error) => write!(formatter, "concurrent change: {error}"),
            Self::Database(error) => write!(formatter, "chat database error: {error}"),
        }
    }
}

impl std::error::Error for ChatError {}

impl From<tokio_postgres::Error> for ChatError {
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

impl From<deadpool_postgres::PoolError> for ChatError {
    fn from(error: deadpool_postgres::PoolError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<MessagingError> for ChatError {
    fn from(error: MessagingError) -> Self {
        match error {
            MessagingError::Restricted => Self::Restricted,
            MessagingError::Invalid(message) => Self::Invalid(message),
            MessagingError::RateLimited {
                retry_after_seconds,
            } => Self::RateLimited {
                retry_after_seconds,
            },
            MessagingError::Retryable(message) => Self::Retryable(message),
            other => Self::Database(other.to_string()),
        }
    }
}

type ChatResult<T> = Result<T, ChatError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatChannelRow {
    pub id: i32,
    pub kind: ChatChannelKind,
    pub max_chars: i32,
    pub seconds_between_lines: i32,
    /// The mute that keeps this player from writing here, if any.
    pub mute: Option<ChatMute>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSendResult {
    pub line: ChatLine,
    /// This was a retry; the line had been stored before.
    pub already_sent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatPage {
    Latest,
    /// Older lines, for scrolling back.
    Before(i64),
    /// Newer lines, for a window that was disconnected (CHT-009).
    After(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatHistory {
    /// Oldest first.
    pub lines: Vec<ChatLine>,
    /// There are more in the direction asked for.
    pub has_more: bool,
}

#[derive(Default, Debug)]
pub struct ChatReactions {
    pub counts: BTreeMap<String, i64>,
    pub mine: Vec<String>,
}

// One query for the whole page. Only the current viewer's choices and
// counts are exposed. A blocked player cannot communicate by reaction.
async fn line_reactions<C: GenericClient + Sync>(
    client: &C,
    viewer: i32,
    ids: &[i32],
) -> ChatResult<BTreeMap<i32, ChatReactions>> {
    let mut result = BTreeMap::<i32, ChatReactions>::new();
    if ids.is_empty() {
        return Ok(result);
    }
    for row in client
        .query(
            "SELECT message_id, reaction_type, count(*) AS total, bool_or(user_id = $1) AS mine
         FROM chat_message_reactions WHERE message_id = ANY($2)
          AND NOT player_has_blocked($1, user_id, 'chat')
         GROUP BY message_id,reaction_type ORDER BY message_id,reaction_type",
            &[&viewer, &ids],
        )
        .await?
    {
        let reactions = result.entry(row.get("message_id")).or_default();
        let kind: String = row.get("reaction_type");
        if row.get("mine") {
            reactions.mine.push(kind.clone());
        }
        reactions.counts.insert(kind, row.get("total"));
    }
    Ok(result)
}

/// Text of a timestamp column in the form of the API.
const SENT_AT: &str =
    "to_char(line.sent_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS sent_at,
     to_char(line.edited_at, 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS edited_at";

// Keep mention boundaries in sync with the browser. Work only on the filtered
// line and bound the number of distinct targets regardless of message length.
fn mention_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    for (offset, _) in text.match_indices('@') {
        if text[..offset]
            .chars()
            .next_back()
            .is_some_and(|c| c == '@' || part(c))
        {
            continue;
        }
        let name = text[offset + 1..]
            .split(|c| !part(c))
            .next()
            .unwrap_or_default();
        if name.is_ascii() && (3..=32).contains(&name.len()) {
            let lower = name.to_ascii_lowercase();
            if !names.contains(&lower) {
                names.push(lower);
            }
            if names.len() == 5 {
                break;
            }
        }
    }
    names
}

impl Database {
    pub async fn chat_mentions(
        &self,
        user: i32,
        prefix: &str,
    ) -> ChatResult<Vec<serde_json::Value>> {
        if !(2..=32).contains(&prefix.len())
            || !prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(ChatError::Invalid("Invalid player prefix".into()));
        }
        let rows = self.pool.get().await?.query(
            "WITH matches AS MATERIALIZED (
                SELECT u.id, u.username, u.universe_id FROM users me JOIN users u ON u.universe_id=me.universe_id
                WHERE me.id=$1 AND me.privacy_erased_at IS NULL AND NOT me.is_banned
                  AND NOT me.privacy_restriction_active AND u.id<>me.id AND NOT u.is_bot
                  AND u.deleted_at IS NULL AND u.privacy_erased_at IS NULL AND NOT u.privacy_erasure_pending
                  AND NOT u.privacy_restriction_active AND NOT u.is_banned
                  AND starts_with(lower(u.username), $2)
                  AND NOT player_has_blocked(me.id,u.id,'chat')
                  AND NOT player_has_blocked(u.id,me.id,'chat')
                ORDER BY lower(u.username),u.id LIMIT 5
             ), board AS (
                SELECT s.user_id, ROW_NUMBER() OVER (ORDER BY s.total_score DESC, s.total_reached_at, s.user_id) AS rank
                FROM leaderboard_accounts a JOIN player_scores s ON s.user_id=a.user_id
                WHERE a.universe_id=(SELECT universe_id FROM matches LIMIT 1)
             )
             SELECT jsonb_build_object('id',m.id,'username',m.username,'rank',board.rank,'allianceTag',a.tag,
                'avatar',(SELECT cosmetic_code FROM player_cosmetics WHERE user_id=m.id AND kind='avatar' AND worn),
                'badges',COALESCE((SELECT jsonb_agg(jsonb_build_object('code',b.code,'name',b.name,'description',b.description) ORDER BY d.display_slot,d.earned_at DESC,b.id)
                   FROM shown_player_badges(m.id) d JOIN badges b ON b.id=d.badge_id),'[]'::jsonb))
                || jsonb_strip_nulls(jsonb_build_object('staffBadge', visible_staff_badge(m.id, 'profile')))
             FROM matches m LEFT JOIN board ON board.user_id=m.id
             LEFT JOIN alliance_members am ON am.user_id=m.id LEFT JOIN alliances a ON a.id=am.alliance_id
             ORDER BY lower(m.username),m.id", &[&user,&prefix.to_ascii_lowercase()]).await?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    /// The channels this player can use now, the universe's first.
    pub async fn chat_channels(&self, user_id: i32) -> ChatResult<Vec<ChatChannelRow>> {
        let client = self.pool.get().await?;
        let mutes = active_chat_mutes(&**client, user_id).await?;
        client
            .query(
                "SELECT channel.id, channel.channel_type, channel.max_message_length,
                        channel.rate_limit_seconds
                 FROM users AS player
                 LEFT JOIN alliance_members AS member ON member.user_id = player.id
                 JOIN chat_channels AS channel
                   ON channel.universe_id = player.universe_id
                   OR channel.alliance_id = member.alliance_id
                 WHERE player.id = $1 AND chat_channel_is_open_to(channel.id, player.id)
                 ORDER BY channel.alliance_id NULLS FIRST, channel.id",
                &[&user_id],
            )
            .await?
            .iter()
            .map(|row| channel_row(row, &mutes))
            .collect()
    }

    /// Only expose the question length. Provider settings stay on the server.
    pub async fn helpbot_limit(&self, user_id: i32) -> ChatResult<Option<i32>> {
        let client = self.pool.get().await?;
        Ok(helpbot_rules(&**client, user_id)
            .await?
            .map(|(limit, _)| limit))
    }

    /// Reserve one request before contacting the provider. Neither the question
    /// nor the answer enters public chat or the quota record.
    pub async fn admit_helpbot(
        &self,
        user_id: i32,
        channel_id: i32,
        question: &str,
    ) -> ChatResult<String> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        // Same lock as a normal send. Read the clock only after acquiring it.
        let account = tx
            .query_opt(
                "SELECT email_verified, helpbot_requests FROM users
             WHERE id=$1 AND NOT is_bot AND NOT is_banned AND account_status='active'
               AND NOT privacy_restriction_active AND NOT privacy_erasure_pending
               AND privacy_erased_at IS NULL AND deleted_at IS NULL FOR NO KEY UPDATE",
                &[&user_id],
            )
            .await?
            .ok_or(ChatError::Restricted)?;
        let channel = tx.query_opt(
            "SELECT id, channel_type, max_message_length, rate_limit_seconds
             FROM chat_channels WHERE id=$1 AND channel_type='help' AND chat_channel_is_open_to(id,$2)",
            &[&channel_id, &user_id],
        ).await?.ok_or(ChatError::ChannelNotFound)?;
        let (max_chars, hourly) = helpbot_rules(&*tx, user_id)
            .await?
            .ok_or(ChatError::ChannelNotFound)?;
        if !account.get::<_, bool>("email_verified") {
            return Err(ChatError::EmailUnverified);
        }
        if let Some(wait) = crate::account_age::wait(&tx, user_id, crate::account_age::CHAT).await?
        {
            return Err(ChatError::AccountTooNew(wait));
        }
        let channel = channel_row(&channel, &active_chat_mutes(&*tx, user_id).await?)?;
        if let Some(mute) = channel.mute {
            return Err(ChatError::Muted(mute));
        }
        let text = check_line(question, max_chars as usize).map_err(ChatError::Invalid)?;
        if helpbot_contact(&text) {
            return Err(ChatError::Invalid(
                "Remove contact details from the question".into(),
            ));
        }
        // Even a word normally masked or reported must not leave the server.
        if keyword_filter(&tx, user_id).await?.0.matches(&text) {
            return Err(ChatError::BlockedWord);
        }
        ensure_pause(&tx, user_id, channel_id, channel.seconds_between_lines).await?;
        let now: i64 = tx
            .query_one(
                "SELECT floor(extract(epoch FROM clock_timestamp()))::BIGINT",
                &[],
            )
            .await?
            .get(0);
        let mut requests: Vec<i64> = account.get("helpbot_requests");
        requests.retain(|at| *at > now - 3600);
        requests.sort_unstable();
        let mut wait = requests.last().map_or(0, |at| {
            at - now + i64::from(channel.seconds_between_lines.max(10))
        });
        // If the quota was reduced, wait for enough older admissions to expire.
        if requests.len() >= hourly {
            wait = wait.max(requests[requests.len() - hourly] - now + 3600);
        }
        if wait > 0 {
            return Err(ChatError::RateLimited {
                retry_after_seconds: wait,
            });
        }
        requests.push(now);
        tx.execute(
            "UPDATE users SET helpbot_requests=$2 WHERE id=$1",
            &[&user_id, &requests],
        )
        .await?;
        tx.commit().await?;
        Ok(text)
    }

    /// Stores one line. `Ok` means stored.
    pub async fn send_chat_line(
        &self,
        user_id: i32,
        channel_id: i32,
        command_id: &str,
        text: &str,
    ) -> ChatResult<ChatSendResult> {
        self.send_chat_reply(user_id, channel_id, command_id, text, None)
            .await
    }

    pub async fn send_chat_reply(
        &self,
        user_id: i32,
        channel_id: i32,
        command_id: &str,
        text: &str,
        reply_to_id: Option<i32>,
    ) -> ChatResult<ChatSendResult> {
        let command_id = check_command_id(command_id).map_err(ChatError::Invalid)?;
        let fingerprint = send_fingerprint(channel_id, text, reply_to_id);
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // One send of a player at a time, so that retries, mutes and the limit hold.
        let account = transaction
            .query_opt(
                "SELECT universe_id, privacy_restriction_active OR is_banned AS restricted
                 FROM users WHERE id = $1 AND privacy_erased_at IS NULL FOR NO KEY UPDATE",
                &[&user_id],
            )
            .await?
            .ok_or(ChatError::Restricted)?;
        if account.get("restricted") {
            return Err(ChatError::Restricted);
        }
        // Leaving the alliance, or being thrown out, comes first or waits.
        transaction
            .execute(
                "SELECT 1 FROM alliance_members WHERE user_id = $1 FOR SHARE",
                &[&user_id],
            )
            .await?;
        let channel = transaction
            .query_opt(
                "SELECT id, channel_type, max_message_length, rate_limit_seconds
                 FROM chat_channels
                 WHERE id = $1 AND chat_channel_is_open_to(id, $2)",
                &[&channel_id, &user_id],
            )
            .await?
            .ok_or(ChatError::ChannelNotFound)?;
        let earlier = transaction
            .query_opt(
                &format!(
                    "SELECT line.id, line.channel_id, line.user_id, author.username, line.message,
                            {SENT_AT}, line.is_deleted, line.request_fingerprint, line.reply_to_id,
                            (SELECT cosmetic_code FROM player_cosmetics
                             WHERE user_id=line.user_id AND kind='avatar' AND worn) AS avatar,
                            visible_staff_badge(line.user_id, (SELECT channel_type::text FROM chat_channels WHERE id=line.channel_id)) AS staff_badge
                     FROM chat_messages AS line JOIN users AS author ON author.id = line.user_id
                     WHERE line.user_id = $1 AND line.command_id = $2"
                ),
                &[&user_id, &command_id],
            )
            .await?;
        if let Some(row) = earlier {
            if row
                .get::<_, Option<&[u8]>>("request_fingerprint")
                .is_none_or(|stored| stored != fingerprint)
            {
                return Err(ChatError::IdempotencyConflict);
            }
            if row.get::<_, bool>("is_deleted") {
                return Err(ChatError::LineNotFound);
            }
            return Ok(ChatSendResult {
                line: chat_line(&row),
                already_sent: true,
            });
        }
        let mutes = active_chat_mutes(&*transaction, user_id).await?;
        if !email_is_verified(&*transaction, user_id).await? {
            return Err(ChatError::EmailUnverified);
        }
        if let Some(wait) =
            crate::account_age::wait(&transaction, user_id, crate::account_age::CHAT).await?
        {
            return Err(ChatError::AccountTooNew(wait));
        }
        let channel = channel_row(&channel, &mutes)?;
        if let Some(mute) = channel.mute {
            return Err(ChatError::Muted(mute));
        }
        let (text, report) = filtered_chat_text(&transaction, user_id, &channel, text).await?;
        ensure_pause(
            &transaction,
            user_id,
            channel_id,
            channel.seconds_between_lines,
        )
        .await?;

        // Held until the commit: times follow the order in which lines appear.
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock($1, $2)",
                &[&CHANNEL_LOCK, &channel_id],
            )
            .await?;
        if let Some(parent) = reply_to_id {
            transaction
                .query_opt(
                    "SELECT 1 FROM chat_messages AS target
                 WHERE target.id = $1 AND target.channel_id = $2 AND NOT target.is_deleted
                   AND NOT player_has_blocked($3,target.user_id,'chat')
                   AND EXISTS (SELECT 1 FROM chat_history_window($2) WHERE id = $1)
                 FOR SHARE OF target",
                    &[&parent, &channel_id, &user_id],
                )
                .await?
                .ok_or(ChatError::LineNotFound)?;
        }
        let row = transaction
            .query_one(
                &format!(
                    "WITH line AS (
                        INSERT INTO chat_messages
                            (channel_id, user_id, message, command_id, request_fingerprint, sent_at, reply_to_id)
                        VALUES ($1, $2, $3, $4, $5, clock_timestamp(), $6)
                        RETURNING *
                     )
                     SELECT line.id, line.channel_id, line.user_id, author.username, line.message,
                            {SENT_AT}, line.reply_to_id, (SELECT cosmetic_code FROM player_cosmetics
                             WHERE user_id=line.user_id AND kind='avatar' AND worn) AS avatar,
                            visible_staff_badge(line.user_id, (SELECT channel_type::text FROM chat_channels WHERE id=line.channel_id)) AS staff_badge
                     FROM line JOIN users AS author ON author.id = line.user_id"
                ),
                &[&channel_id, &user_id, &text, &command_id, &&fingerprint[..], &reply_to_id],
            )
            .await?;
        let line = chat_line(&row);
        if report {
            transaction
                .execute(
                    "INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
                     VALUES ($1, 'chat_line', $2, $3)",
                    &[&account.get::<_, i64>("universe_id"), &line.id, &user_id],
                )
                .await?;
        }
        if channel.kind == ChatChannelKind::Global {
            let names = mention_names(&line.text);
            if !names.is_empty() {
                let targets = transaction.query(
                    "SELECT id FROM users WHERE universe_id=$1 AND id<>$2
                      AND lower(username)=ANY($3::text[]) AND NOT is_bot AND NOT is_banned
                      AND deleted_at IS NULL AND privacy_erased_at IS NULL
                      AND NOT privacy_erasure_pending AND NOT privacy_restriction_active
                      AND chat_channel_is_open_to($4,id)
                      AND NOT player_has_blocked(id,$2,'chat') AND NOT player_has_blocked($2,id,'chat')
                     ORDER BY id LIMIT 5",
                    &[&account.get::<_,i64>("universe_id"), &user_id, &names, &channel_id]).await?;
                for target in targets {
                    let notice = crate::NotificationInput {
                        metadata: Some(
                            serde_json::json!({"event":"chat_mention", "fromUserId":user_id,
                            "lineId":line.id, "channelId":channel_id}),
                        ),
                        ..crate::NotificationInput::of(target.get("id"), "chat_mention")
                    };
                    crate::notify(&transaction, &notice)
                        .await
                        .map_err(|error| ChatError::Database(error.to_string()))?;
                }
            }
        }
        transaction.commit().await?;
        Ok(ChatSendResult {
            line,
            already_sent: false,
        })
    }

    /// Edit or withdraw one's own message. Neither operation creates a new
    /// post, changes the original timestamp, or repeats mention notifications.
    pub async fn change_own_chat_line(
        &self,
        user_id: i32,
        line_id: i64,
        replacement: Option<&str>,
    ) -> ChatResult<serde_json::Value> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let account = tx
            .query_opt(
                "SELECT universe_id, email_verified FROM users
             WHERE id=$1 AND NOT is_banned AND NOT is_bot AND account_status='active'
               AND NOT privacy_restriction_active AND NOT privacy_erasure_pending
               AND privacy_erased_at IS NULL AND deleted_at IS NULL FOR NO KEY UPDATE",
                &[&user_id],
            )
            .await?
            .ok_or(ChatError::Restricted)?;
        tx.execute(
            "SELECT 1 FROM alliance_members WHERE user_id = $1 FOR SHARE",
            &[&user_id],
        )
        .await?;
        let row = tx.query_opt(
            "SELECT c.id, c.channel_type, c.rate_limit_seconds, c.max_message_length,
                    line.message, to_char(line.edited_at, 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS edited
             FROM chat_messages line JOIN chat_channels c ON c.id=line.channel_id
             WHERE line.id=$1::BIGINT AND line.user_id=$2 AND NOT line.is_deleted
               AND line.message_type='text' AND chat_channel_is_open_to(c.id,$2)
             FOR SHARE OF c FOR UPDATE OF line",
            &[&line_id, &user_id],
        ).await?.ok_or(ChatError::LineNotFound)?;
        let channel_id: i32 = row.get("id");
        let mut answer = serde_json::json!({"lineId":line_id, "channelId":channel_id});
        if let Some(raw) = replacement {
            if !account.get::<_, bool>("email_verified") {
                return Err(ChatError::EmailUnverified);
            }
            if let Some(wait) =
                crate::account_age::wait(&tx, user_id, crate::account_age::CHAT).await?
            {
                return Err(ChatError::AccountTooNew(wait));
            }
            let channel = channel_row(&row, &active_chat_mutes(&*tx, user_id).await?)?;
            if let Some(mute) = channel.mute {
                return Err(ChatError::Muted(mute));
            }
            if channel.kind == ChatChannelKind::Help
                && ["@helpbot", "/helpbot"]
                    .iter()
                    .any(|key| raw.to_ascii_lowercase().contains(*key))
            {
                return Err(ChatError::Invalid("Ask HelpBot separately".into()));
            }
            let (text, report) = filtered_chat_text(&tx, user_id, &channel, raw).await?;
            // Step 06 stores edited_at without a zone. Use UTC explicitly in
            // both directions, including on shards with a non-UTC timezone.
            let check = tx
                .query_one(
                    "SELECT sent_at > clock_timestamp() - INTERVAL '30 minutes' AS timely,
                        CASE WHEN edited_at IS NOT NULL THEN
                            seconds_left(edited_at AT TIME ZONE 'UTC', $2::INTEGER)
                        ELSE 0 END AS wait
                 FROM chat_messages WHERE id=$1::BIGINT",
                    &[&line_id, &channel.seconds_between_lines.max(1)],
                )
                .await?;
            if !check.get::<_, bool>("timely") {
                return Err(ChatError::EditExpired);
            }
            let edited = if text == row.get::<_, &str>("message") {
                row.get::<_, Option<String>>("edited")
            } else {
                let wait: i64 = check.get("wait");
                if wait > 0 {
                    return Err(ChatError::RateLimited {
                        retry_after_seconds: wait,
                    });
                }
                let updated = tx.query_opt(
                    "UPDATE chat_messages SET edit_history=edit_history || jsonb_build_array(
                         jsonb_build_object('text',message,'from',COALESCE(edited_at AT TIME ZONE 'UTC',sent_at))),
                         is_edited=TRUE, edited_at=clock_timestamp() AT TIME ZONE 'UTC', message=$2
                     WHERE id=$1::BIGINT AND sent_at > clock_timestamp() - INTERVAL '30 minutes'
                     RETURNING to_char(edited_at, 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')",
                    &[&line_id,&text],
                ).await?.ok_or(ChatError::EditExpired)?;
                if report {
                    tx.execute(
                        "INSERT INTO moderation_cases (universe_id,subject_kind,subject_id,accused_id)
                         VALUES ($1,'chat_line',$2,$3)
                         ON CONFLICT (subject_kind,subject_id) DO UPDATE
                         SET status='open', closed_at=NULL, last_reported_at=clock_timestamp()",
                        &[&account.get::<_,i64>("universe_id"),&line_id,&user_id],
                    ).await?;
                }
                Some(updated.get::<_, String>(0))
            };
            answer["text"] = text.into();
            answer["editedAt"] = edited.into();
        } else {
            // Withdrawal remains available while muted. Retain the text in
            // the same soft-deleted row that a moderator can review.
            if tx.execute(
                "UPDATE chat_messages SET is_deleted=TRUE, deleted_at=clock_timestamp() AT TIME ZONE 'UTC'
                 WHERE id=$1::BIGINT AND sent_at > clock_timestamp() - INTERVAL '5 minutes'",
                &[&line_id],
            ).await? == 0 {
                return Err(ChatError::DeleteExpired);
            }
        }
        tx.commit().await?;
        Ok(answer)
    }

    /// Lines of a channel this player can use, without those of players they
    /// have blocked (CHT-003, CHT-008).
    pub async fn chat_history(
        &self,
        user_id: i32,
        channel_id: i32,
        page: ChatPage,
        limit: Option<i64>,
    ) -> ChatResult<ChatHistory> {
        let limit = limit.unwrap_or(HISTORY_PAGE).clamp(1, MAX_HISTORY_PAGE);
        let client = self.pool.get().await?;
        if !client
            .query_one(
                "SELECT chat_channel_is_open_to($1, $2) AS open",
                &[&channel_id, &user_id],
            )
            .await?
            .get::<_, bool>("open")
        {
            return Err(ChatError::ChannelNotFound);
        }
        let oldest_first = matches!(page, ChatPage::After(_));
        let bound = match page {
            ChatPage::Latest => None,
            ChatPage::Before(id) | ChatPage::After(id) => Some(id),
        };
        let (comparison, order) = if oldest_first {
            (
                newer_than("chat_messages", "line.", "sent_at", "$3::BIGINT"),
                "ASC",
            )
        } else {
            (
                older_than("chat_messages", "line.", "sent_at", "$3::BIGINT"),
                "DESC",
            )
        };
        let statement=format!(
            "SELECT line.id, line.channel_id, line.user_id, author.username, line.message, {SENT_AT},
                    line.reply_to_id, (SELECT cosmetic_code FROM player_cosmetics
                     WHERE user_id=line.user_id AND kind='avatar' AND worn) AS avatar,
                    visible_staff_badge(line.user_id, (SELECT channel_type::text FROM chat_channels WHERE id=line.channel_id)) AS staff_badge
             FROM chat_history_window($1) AS line JOIN users AS author ON author.id = line.user_id
             WHERE NOT player_has_blocked($2, line.user_id, 'chat')
               AND {comparison}
             ORDER BY line.sent_at {order}, line.id {order} LIMIT $4"
        );
        let rows = client
            .query(&statement, &[&channel_id, &user_id, &bound, &(limit + 1)])
            .await?;
        let wanted = usize::try_from(limit).unwrap_or_default();
        let mut lines = rows.iter().take(wanted).map(chat_line).collect::<Vec<_>>();
        let ids = lines.iter().map(|line| line.id as i32).collect::<Vec<_>>();
        let mut reactions = line_reactions(&**client, user_id, &ids).await?;
        for line in &mut lines {
            if let Some(summary) = reactions.remove(&(line.id as i32)) {
                line.reactions = summary.counts;
                line.my_reactions = summary.mine;
            }
        }
        if !oldest_first {
            lines.reverse();
        }
        Ok(ChatHistory {
            lines,
            has_more: rows.len() > wanted,
        })
    }

    /// Set explicit state so repeated requests never undo a reaction.
    /// The line, its audience and restrictions are checked in the same transaction.
    pub async fn chat_reactions(
        &self,
        user_id: i32,
        line_id: i32,
        change: Option<(&str, bool)>,
    ) -> ChatResult<(i32, ChatReactions)> {
        if let Some((reaction, _)) = change {
            if !matches!(
                reaction,
                "thumbs_up" | "thumbs_down" | "rofl" | "clap" | "angry" | "cry"
            ) {
                return Err(ChatError::Invalid("Unknown reaction".into()));
            }
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        if change.is_some() {
            transaction.query_opt(
                "SELECT 1 FROM users WHERE id=$1 AND NOT privacy_restriction_active AND NOT is_banned
                 AND privacy_erased_at IS NULL FOR NO KEY UPDATE",&[&user_id]
            ).await?.ok_or(ChatError::Restricted)?;
        }
        let row = transaction
            .query_opt(
                "SELECT line.channel_id FROM chat_messages line
             JOIN chat_channels channel ON channel.id=line.channel_id
             WHERE line.id=$1 AND channel.channel_type='global' AND NOT line.is_deleted
               AND chat_channel_is_open_to(channel.id,$2)
               AND NOT player_has_blocked($2,line.user_id,'chat')
               AND NOT player_has_blocked(line.user_id,$2,'chat')
               AND EXISTS (SELECT 1 FROM chat_history_window(line.channel_id) WHERE id=line.id)
             FOR SHARE OF line",
                &[&line_id, &user_id],
            )
            .await?
            .ok_or(ChatError::LineNotFound)?;
        let channel_id: i32 = row.get("channel_id");
        if let Some((reaction, active)) = change {
            if !email_is_verified(&*transaction, user_id).await? {
                return Err(ChatError::EmailUnverified);
            }
            if let Some(wait) =
                crate::account_age::wait(&transaction, user_id, crate::account_age::CHAT).await?
            {
                return Err(ChatError::AccountTooNew(wait));
            }
            if let Some(mute) = active_chat_mutes(&*transaction, user_id)
                .await?
                .into_iter()
                .find(|mute| mute.channel_id.is_none_or(|id| id == channel_id))
            {
                return Err(ChatError::Muted(mute));
            }
            let statement = if active {
                "INSERT INTO chat_message_reactions(message_id,user_id,reaction_type)
                 VALUES($1,$2,$3) ON CONFLICT(message_id,user_id,reaction_type) DO NOTHING"
            } else {
                "DELETE FROM chat_message_reactions WHERE message_id=$1 AND user_id=$2 AND reaction_type=$3"
            };
            let changed = transaction
                .execute(statement, &[&line_id, &user_id, &reaction])
                .await?;
            if changed > 0 {
                transaction.execute(
                    "INSERT INTO live_events(chat_channel_id,chat_line_id,event_type,payload)
                     VALUES ($1,$2,'chat.reactions',jsonb_build_object('channelId',$1::INTEGER,'lineId',$2::INTEGER))",
                     &[&channel_id,&line_id]
                ).await?;
            }
        }
        let summary = line_reactions(&*transaction, user_id, &[line_id])
            .await?
            .remove(&line_id)
            .unwrap_or_default();
        transaction.commit().await?;
        Ok((channel_id, summary))
    }

    /// Reports a line that this player can see. Returns the number of the case.
    pub async fn report_chat_line(
        &self,
        reporter_id: i32,
        line_id: i64,
        reason: ReportReason,
        note: Option<&str>,
    ) -> ChatResult<i64> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let line = transaction
            .query_opt(
                "SELECT line.user_id, line.message, channel.alliance_id IS NULL AS public
                 FROM chat_messages AS line
                 JOIN chat_channels AS channel ON channel.id = line.channel_id
                 WHERE line.id = $1::BIGINT AND NOT line.is_deleted
                   AND chat_channel_is_open_to(line.channel_id, $2)
                 FOR SHARE OF line",
                &[&line_id, &reporter_id],
            )
            .await?
            .ok_or(ChatError::LineNotFound)?;
        let author_id = line.get::<_, i32>("user_id");
        if author_id == reporter_id {
            return Err(ChatError::Invalid("You cannot report yourself".to_string()));
        }
        let case_id = file_player_report(
            &transaction,
            &PlayerReport {
                reporter_id,
                kind: ReportedKind::ChatLine,
                subject_id: line_id,
                accused_id: Some(author_id),
                reason,
                note,
                // Alliance chat is not public; staff opens it through the case.
                reported_text: line.get::<_, bool>("public").then(|| line.get("message")),
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(case_id)
    }

    /// Deletes mutes that are over. They have no effect any more (CHT-007).
    pub async fn cleanup_expired_chat_restrictions(&self, now_unix: i64) -> DbResult<i64> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let affected = client
            .execute(
                "DELETE FROM chat_restrictions
                 WHERE expires_at IS NOT NULL
                   AND expires_at <= TIMESTAMPTZ 'epoch' + ($1::BIGINT * INTERVAL '1 second')",
                &[&now_unix],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(affected as i64)
    }
}

// ---------------------------------------------------------------------------
// For staff. The caller checks the permission and writes the audit entry.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMute {
    pub id: i32,
    pub user_id: i32,
    /// `None`: in every channel.
    pub channel_id: Option<i32>,
    pub reason: String,
    /// `None`: for good.
    pub expires_at_unix: Option<i64>,
}

const MUTE_COLUMNS: &str = "id, user_id, channel_id, COALESCE(reason, '') AS reason,
    EXTRACT(EPOCH FROM expires_at)::BIGINT AS expires_at_unix";

/// Mutes a player, in place of a mute for the same channel (CHT-006). A line that
/// is being sent at this moment comes first or is refused.
pub async fn set_chat_mute(
    transaction: &Transaction<'_>,
    user_id: i32,
    channel_id: Option<i32>,
    reason: &str,
    muted_by: Option<i32>,
    expires_at_unix: Option<i64>,
) -> Result<ChatMute, tokio_postgres::Error> {
    transaction
        .execute(
            "SELECT 1 FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?;
    transaction
        .query_one(
            &format!(
                "INSERT INTO chat_restrictions
                    (user_id, channel_id, restriction_type, reason, restricted_by, expires_at)
                 VALUES ($1, $2, 'mute', $3, $4,
                         TIMESTAMPTZ 'epoch' + $5::BIGINT * INTERVAL '1 second')
                 ON CONFLICT (user_id, (COALESCE(channel_id, 0)), restriction_type) DO UPDATE
                 SET reason = EXCLUDED.reason, restricted_by = EXCLUDED.restricted_by,
                     expires_at = EXCLUDED.expires_at, created_at = now()
                 RETURNING {MUTE_COLUMNS}"
            ),
            &[&user_id, &channel_id, &reason, &muted_by, &expires_at_unix],
        )
        .await
        .map(|row| chat_mute(&row))
}

/// Ends a running mute. `None` if there was none for this channel.
pub async fn lift_chat_mute(
    transaction: &Transaction<'_>,
    user_id: i32,
    channel_id: Option<i32>,
) -> Result<Option<ChatMute>, tokio_postgres::Error> {
    let lifted = transaction
        .query_opt(
            &format!(
                "DELETE FROM chat_restrictions
                 WHERE user_id = $1 AND channel_id IS NOT DISTINCT FROM $2::INTEGER
                   AND restriction_type = 'mute'
                   AND (expires_at IS NULL OR expires_at > now())
                 RETURNING {MUTE_COLUMNS}"
            ),
            &[&user_id, &channel_id],
        )
        .await?;
    Ok(lifted.map(|row| chat_mute(&row)))
}

/// The running mutes of a player, the one that lasts longest first.
pub async fn active_chat_mutes<C>(
    client: &C,
    user_id: i32,
) -> Result<Vec<ChatMute>, tokio_postgres::Error>
where
    C: GenericClient + Sync,
{
    Ok(client
        .query(
            &format!(
                "SELECT {MUTE_COLUMNS} FROM chat_restrictions
                 WHERE user_id = $1 AND restriction_type = 'mute'
                   AND (expires_at IS NULL OR expires_at > clock_timestamp())
                 ORDER BY expires_at DESC NULLS FIRST, id"
            ),
            &[&user_id],
        )
        .await?
        .iter()
        .map(chat_mute)
        .collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeletedChatLine {
    pub universe_id: i64,
    pub author_id: i32,
}

/// Takes a line out of the chat and of open windows. It stays stored until the
/// retention period ends. `None` if it is unknown or already deleted.
pub async fn delete_chat_line(
    transaction: &Transaction<'_>,
    line_id: i64,
) -> Result<Option<DeletedChatLine>, tokio_postgres::Error> {
    let deleted = transaction
        .query_opt(
            "UPDATE chat_messages AS line SET is_deleted = TRUE, deleted_at = now()
             FROM users AS author, chat_channels AS channel
             WHERE line.id = $1::BIGINT AND NOT line.is_deleted
               AND author.id = line.user_id AND channel.id = line.channel_id
             RETURNING COALESCE(channel.universe_id, author.universe_id) AS universe_id,
                       line.user_id",
            &[&line_id],
        )
        .await?;
    Ok(deleted.map(|row| DeletedChatLine {
        universe_id: row.get("universe_id"),
        author_id: row.get("user_id"),
    }))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ChatLogSearch<'a> {
    pub channel: Option<ChatChannelKind>,
    pub author_id: Option<i32>,
    /// Anywhere in the line, in any case.
    pub text: Option<&'a str>,
    /// Continues after the last id of the previous page.
    pub before: Option<i64>,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLogLine {
    pub channel: String,
    pub reply_to_id: Option<i32>,
    pub avatar: Option<String>,
    pub id: i64,
    pub channel_id: i32,
    pub author_id: i32,
    /// `None` for an erased account.
    pub author: Option<String>,
    pub text: String,
    pub sent_at: String,
    pub edited_at: Option<String>,
    pub edit_history: serde_json::Value,
    pub deleted: bool,
}

/// The public channels of a universe, newest line first, deleted ones included
/// (CHT-010). Alliance chat is never part of it.
pub async fn search_chat_log<C>(
    client: &C,
    universe_id: i64,
    search: &ChatLogSearch<'_>,
) -> Result<Vec<ChatLogLine>, tokio_postgres::Error>
where
    C: GenericClient + Sync,
{
    let kind = search.channel.map(ChatChannelKind::key);
    let limit = search.limit.clamp(1, MAX_HISTORY_PAGE);
    Ok(client
        .query(
            &format!(
                "SELECT {LOG_COLUMNS}
                 FROM chat_messages AS line
                 JOIN chat_channels AS channel ON channel.id = line.channel_id
                 JOIN users AS author ON author.id = line.user_id
                 WHERE channel.universe_id = $1
                   AND ($2::TEXT IS NULL OR channel.channel_type = $2)
                   AND ($3::INTEGER IS NULL OR line.user_id = $3)
                   AND ($4::TEXT IS NULL OR strpos(lower(line.message), lower($4)) > 0
                        OR EXISTS (SELECT 1 FROM jsonb_array_elements(line.edit_history) previous
                                   WHERE strpos(lower(previous->>'text'), lower($4)) > 0))
                   AND {}
                 ORDER BY line.sent_at DESC, line.id DESC LIMIT $6",
                older_than("chat_messages", "line.", "sent_at", "$5::BIGINT"),
                LOG_COLUMNS = log_columns()
            ),
            &[
                &universe_id,
                &kind,
                &search.author_id,
                &search.text,
                &search.before,
                &limit,
            ],
        )
        .await?
        .iter()
        .map(log_line)
        .collect())
}

/// A reported line and those before it in its channel, oldest first: the only way
/// for staff to read alliance chat. Who opened the case is recorded in the same
/// transaction, so nothing may be shown unless that commits. `None` for cases
/// about anything else; empty once the line was erased.
pub async fn open_reported_chat_line(
    transaction: &Transaction<'_>,
    case_id: i64,
    staff_id: i32,
) -> Result<Option<Vec<ChatLogLine>>, tokio_postgres::Error> {
    let Some(case) = transaction
        .query_opt(
            "SELECT subject_id FROM moderation_cases WHERE id = $1 AND subject_kind = 'chat_line'",
            &[&case_id],
        )
        .await?
    else {
        return Ok(None);
    };
    transaction
        .execute(
            "INSERT INTO moderation_case_openings (case_id, opened_by) VALUES ($1, $2)",
            &[&case_id, &staff_id],
        )
        .await?;
    let mut lines = transaction
        .query(
            &format!(
                "SELECT {}
                 FROM chat_messages AS reported
                 JOIN chat_messages AS line
                   ON line.channel_id = reported.channel_id
                  AND (line.sent_at, line.id) <= (reported.sent_at, reported.id)
                 JOIN users AS author ON author.id = line.user_id
                 JOIN chat_channels AS channel ON channel.id = line.channel_id
                 WHERE reported.id = $1::BIGINT
                 ORDER BY line.sent_at DESC, line.id DESC LIMIT $2",
                log_columns()
            ),
            &[
                &case.get::<_, i64>("subject_id"),
                &(REPORT_CONTEXT_LINES + 1),
            ],
        )
        .await?
        .iter()
        .map(log_line)
        .collect::<Vec<_>>();
    lines.reverse();
    Ok(Some(lines))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn helpbot_rules(
    client: &impl GenericClient,
    user_id: i32,
) -> ChatResult<Option<(i32, usize)>> {
    let rows = client.query(
        "SELECT parameter_key, COALESCE(u.game_settings ->> parameter_key, current_value) AS value
         FROM users p JOIN universes u ON p.universe_id=u.id CROSS JOIN config_parameters
         WHERE p.id=$1 AND p.privacy_erased_at IS NULL AND retired_at IS NULL
           AND parameter_key IN ('gameplay.helpbot_enabled','gameplay.helpbot_questions_per_hour','gameplay.helpbot_max_chars')",
        &[&user_id],
    ).await?;
    let value = |key| {
        rows.iter()
            .find(|r| r.get::<_, &str>(0) == key)
            .map(|r| r.get::<_, &str>(1))
    };
    if value("gameplay.helpbot_enabled") != Some("true") {
        return Ok(None);
    }
    let chars = value("gameplay.helpbot_max_chars")
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|n| (50..=800).contains(n));
    let hourly = value("gameplay.helpbot_questions_per_hour")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| (1..=60).contains(n));
    Ok(chars.zip(hourly))
}

fn helpbot_contact(text: &str) -> bool {
    if text.contains(['@', '＠', '﹫']) {
        return true;
    }
    let mut digits = 0;
    for ch in text.chars() {
        if ch.is_numeric() {
            digits += 1;
            if digits >= 7 {
                return true;
            }
        } else if !ch.is_whitespace() && !matches!(ch, '+' | '-' | '.' | '(' | ')' | '–' | '‑')
        {
            digits = 0;
        }
    }
    false
}

/// Return the filtered text and whether the moderation team needs a case.
// Only distinct common words vote. Short, ambiguous, and mixed lines pass.
fn likely_foreign(text: &str, required: i32, minimum: i32) -> bool {
    const WORDS:[&str;6]=[
        "the this these those and how are can you my for from have with would need your where about what when looking want trade hello there please everyone any some that should will does not",
        "ich du der die das ein eine uns und ist sind haben wie kann bitte für suche wer was mein diese hier mir mit nicht möchte hallo tauschen jemand noch auch",
        "hola buenos tengo estoy necesito puede alguien ayuda para por donde dónde quiero esto que con una las los cómo esta cambiar gracias hay quién algún puede vender quisiera",
        "bonjour salut merci je suis nous vous mon mes cherche cette comment des est avec pour faire besoin peux qui peut échanger dans aide pas les une quel voudrais sur",
        "ciao buongiorno grazie sono cerco qualcuno questa questo che per come mio miei della delle non chi può aiuto scambiare vorrei dove posso avete ho bisogno vendere",
        "olá bom obrigado obrigada eu tenho estou alguém por uma para como onde preciso isto dos das com meu meus quero trocar ajuda que pode vender vocês quem não está são"
    ];
    let lower = text.to_lowercase();
    let mut words = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>();
    if words.len() < minimum as usize {
        return false;
    }
    words.sort_unstable();
    words.dedup();
    let scores = WORDS.map(|terms| {
        terms
            .split_whitespace()
            .filter(|w| words.binary_search(w).is_ok())
            .count()
    });
    let Some(own) = required.checked_sub(1).and_then(|n| scores.get(n as usize)) else {
        return false;
    };
    let best = scores.iter().copied().max().unwrap_or_default();
    best >= 4 && best >= own + 3 && scores.iter().filter(|&&s| s == best).count() == 1
}

#[test]
fn language_review_leaves_uncertain_messages_alone() {
    assert!(likely_foreign(
        "Hallo ich möchte bitte mit jemand tauschen",
        1,
        5
    ));
    assert!(!likely_foreign(
        "Hallo ich möchte bitte mit jemand tauschen",
        2,
        5
    ));
    assert!(!likely_foreign("hello hello hello hello hello", 2, 5));
    assert!(!likely_foreign("3:42:1 12k crystal", 1, 5));
}

async fn filtered_chat_text(
    transaction: &Transaction<'_>,
    user_id: i32,
    channel: &ChatChannelRow,
    text: &str,
) -> ChatResult<(String, bool)> {
    let max_chars = usize::try_from(channel.max_chars).unwrap_or_default();
    let text = check_line(text, max_chars).map_err(ChatError::Invalid)?;
    // A pasted alliance request must never silently become a public message.
    if channel.kind != ChatChannelKind::Alliance
        && text.split_whitespace().next().is_some_and(|word| {
            ["/resources", "/support", "/reinforce", "/coords"]
                .iter()
                .any(|command| word.eq_ignore_ascii_case(command))
        })
    {
        return Err(ChatError::Invalid(
            "This command is only for alliance chat".into(),
        ));
    }
    let (filter, action) = keyword_filter(transaction, user_id).await?;
    let mut language_report = false;
    if channel.kind != ChatChannelKind::Alliance {
        let row = transaction
            .query_one(
                "SELECT fair_play_value(universe_id,'language')::int AS lang,
           fair_play_value(universe_id,'language_min_words')::int AS minimum,
           fair_play_value(universe_id,'language_report_only')::bool AS review,
           fair_play_exempt(id,universe_id,'language') AS exempt FROM users WHERE id=$1",
                &[&user_id],
            )
            .await?;
        let required: i32 = row.get("lang");
        if required != 0
            && !row.get::<_, bool>("exempt")
            && likely_foreign(&text, required, row.get("minimum"))
        {
            if !row.get::<_, bool>("review") {
                return Err(ChatError::Invalid(
                    "Use the public chat language listed in Universe rules".into(),
                ));
            }
            language_report = true;
        }
    }
    let blocked = filter.matches(&text);
    let text = match action {
        FilterAction::Refuse if blocked => return Err(ChatError::BlockedWord),
        FilterAction::Hide if blocked => filter.hide(&text),
        _ => text,
    };
    Ok((
        text,
        language_report || (blocked && action == FilterAction::Report),
    ))
}

/// One line per player, channel and pause. Deleted rows still count.
async fn ensure_pause(
    transaction: &Transaction<'_>,
    user_id: i32,
    channel_id: i32,
    seconds: i32,
) -> ChatResult<()> {
    let wait = transaction
        .query_opt(
            "SELECT seconds_left(sent_at, $3::INTEGER) AS wait
             FROM chat_messages WHERE user_id = $1 AND channel_id = $2
             ORDER BY sent_at DESC, id DESC LIMIT 1",
            &[&user_id, &channel_id, &seconds],
        )
        .await?
        .map_or(0, |row| row.get::<_, i64>("wait"));
    if wait > 0 {
        return Err(ChatError::RateLimited {
            retry_after_seconds: wait,
        });
    }
    Ok(())
}

/// Read for every line, so a change of the setting counts at once.
async fn keyword_filter(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> ChatResult<(WordFilter, FilterAction)> {
    let row = transaction
        .query_one(
            "SELECT COALESCE(u.game_settings ->> words.parameter_key, words.current_value) AS words,
                    COALESCE(u.game_settings ->> action.parameter_key, action.current_value) AS action
             FROM users sender JOIN universes u ON u.id = sender.universe_id
             JOIN config_parameters words ON words.parameter_key = 'chat.blocked_words'
             JOIN config_parameters action ON action.parameter_key = 'chat.filter_action'
             WHERE sender.id = $1 AND words.retired_at IS NULL AND action.retired_at IS NULL",
            &[&user_id],
        )
        .await?;
    let words = row
        .get::<_, Option<&str>>("words")
        .and_then(|value| serde_json::from_str::<BTreeMap<String, Vec<String>>>(value).ok());
    let action = row
        .get::<_, Option<&str>>("action")
        .and_then(FilterAction::parse);
    match (words, action) {
        (Some(words), Some(action)) => Ok((WordFilter::new(&words), action)),
        _ => Err(ChatError::Database(
            "setting chat.blocked_words or chat.filter_action is missing or malformed".to_string(),
        )),
    }
}

fn send_fingerprint(channel_id: i32, text: &str, reply_to: Option<i32>) -> [u8; 32] {
    let mut hash = Sha256::new()
        .chain_update(channel_id.to_be_bytes())
        .chain_update(text.as_bytes());
    // UTF-8 cannot contain FF. Plain messages keep their existing fingerprint.
    if let Some(id) = reply_to {
        hash.update([0xff]);
        hash.update(id.to_be_bytes());
    }
    hash.finalize().into()
}

fn channel_row(row: &Row, mutes: &[ChatMute]) -> ChatResult<ChatChannelRow> {
    let id = row.get("id");
    let kind = row.get::<_, &str>("channel_type");
    Ok(ChatChannelRow {
        id,
        kind: ChatChannelKind::parse(kind)
            .ok_or_else(|| ChatError::Database(format!("unknown chat channel type {kind}")))?,
        max_chars: row.get("max_message_length"),
        seconds_between_lines: row.get("rate_limit_seconds"),
        mute: mutes
            .iter()
            .find(|mute| mute.channel_id.is_none_or(|channel| channel == id))
            .cloned(),
    })
}

/// Needs the columns id, channel_id, user_id, username, message and sent_at.
pub(crate) fn chat_line(row: &Row) -> ChatLine {
    ChatLine {
        id: i64::from(row.get::<_, i32>("id")),
        channel_id: row.get("channel_id"),
        author_id: row.get("user_id"),
        author: row.get("username"),
        avatar: row.get("avatar"),
        text: row.get("message"),
        sent_at: row.get("sent_at"),
        edited_at: row.get("edited_at"),
        reply_to_id: row.get("reply_to_id"),
        staff_badge: row.get("staff_badge"),
        reactions: BTreeMap::new(),
        my_reactions: Vec::new(),
    }
}

fn chat_mute(row: &Row) -> ChatMute {
    ChatMute {
        id: row.get("id"),
        user_id: row.get("user_id"),
        channel_id: row.get("channel_id"),
        reason: row.get("reason"),
        expires_at_unix: row.get("expires_at_unix"),
    }
}

fn log_columns() -> String {
    format!(
        "line.id, line.channel_id, channel.channel_type, line.user_id, line.message, line.is_deleted, line.edit_history, {SENT_AT},
         line.reply_to_id, CASE WHEN author.privacy_erased_at IS NULL THEN
             (SELECT cosmetic_code FROM player_cosmetics WHERE user_id = line.user_id AND kind='avatar' AND worn)
         END AS avatar,
         CASE WHEN author.privacy_erased_at IS NULL THEN author.username END AS username"
    )
}

fn log_line(row: &Row) -> ChatLogLine {
    ChatLogLine {
        channel: row.get("channel_type"),
        reply_to_id: row.get("reply_to_id"),
        avatar: row.get("avatar"),
        id: i64::from(row.get::<_, i32>("id")),
        channel_id: row.get("channel_id"),
        author_id: row.get("user_id"),
        author: row.get("username"),
        text: row.get("message"),
        sent_at: row.get("sent_at"),
        edited_at: row.get("edited_at"),
        edit_history: row.get("edit_history"),
        deleted: row.get("is_deleted"),
    }
}
