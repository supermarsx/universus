//! Hints for open windows (RTM-001 to RTM-010), read by the realtime gateways.
//!
//! Triggers write the table `live_events` together with the change that a row is
//! about (step 226). Each reader remembers what its last look could see and asks
//! for the rest. A transaction that commits late, or out of the order of the
//! ids, is therefore read when it commits, and holds back no other.

use tokio_postgres::types::Json;
use tokio_postgres::Row;

use crate::chat::chat_line;
use crate::{ChatLine, Database, DbResult};

/// How long rows stay after every reader could see them.
pub const LIVE_EVENT_RETENTION_MINUTES: i32 = 10;

/// Where a reader is: the transactions it has seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCursor(String);

#[derive(Debug, Clone, PartialEq)]
pub struct LiveEvent {
    pub id: i64,
    pub event_type: String,
    pub audience: LiveAudience,
    pub content: LiveContent,
    pub created_at_unix: i64,
}

/// Who may have an event, as of the moment it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveAudience {
    Player {
        universe_id: i64,
        user_id: i32,
    },
    /// Everybody in it, for work on very many rows.
    Universe {
        universe_id: i64,
    },
    ChatChannel {
        universe_id: i64,
        channel_id: i32,
        /// The members of an alliance; `None` for a channel of the whole universe.
        members: Option<Vec<i32>>,
        /// Players who have blocked the author.
        hidden_from: Vec<i32>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveContent {
    /// Numbers and states only.
    Hint(serde_json::Value),
    ChatLine(ChatLine),
}

/// The upper limit matters in a restored copy only, whose transactions are counted
/// anew.
const READ_LIVE_EVENTS: &str = "
    SELECT pg_current_snapshot()::TEXT AS snapshot, event.*
    FROM (SELECT 1) AS one
    LEFT JOIN LATERAL (
        SELECT event.id AS event_id, event.event_type, event.payload,
               EXTRACT(EPOCH FROM event.created_at)::BIGINT AS created_at_unix,
               event.user_id AS reader_id, event.chat_channel_id,
               COALESCE(event.universe_id, reader.universe_id, channel.universe_id,
                        founder.universe_id) AS universe_id,
               CASE WHEN channel.alliance_id IS NOT NULL THEN ARRAY(
                   SELECT member.user_id FROM alliance_members AS member
                   WHERE member.alliance_id = channel.alliance_id
               ) END AS members,
               ARRAY(
                   SELECT block.user_id FROM player_blocks AS block
                   WHERE block.blocked_user_id = line.user_id
                     AND player_has_blocked(block.user_id, line.user_id, 'chat')
               ) AS hidden_from,
               line.id, line.channel_id, line.user_id, line.message, author.username,
               line.reply_to_id, (SELECT cosmetic_code FROM player_cosmetics
                WHERE user_id=line.user_id AND kind='avatar' AND worn) AS avatar,
               visible_staff_badge(line.user_id, channel.channel_type::text) AS staff_badge,
               to_char(line.sent_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
                   AS sent_at,
               to_char(line.edited_at, 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS edited_at
        FROM live_events AS event
        LEFT JOIN users AS reader ON reader.id = event.user_id
        LEFT JOIN chat_channels AS channel
               ON channel.id = event.chat_channel_id AND channel.is_active
        LEFT JOIN alliances AS alliance ON alliance.id = channel.alliance_id
        LEFT JOIN users AS founder ON founder.id = alliance.founder_id
        LEFT JOIN chat_messages AS line ON line.id = event.chat_line_id
               AND event.event_type IN ('chat.line','chat.edited','chat.reactions') AND NOT line.is_deleted
               AND line.sent_at >= statement_timestamp() - INTERVAL '48 hours'
        LEFT JOIN users AS author ON author.id = line.user_id
        WHERE event.transaction_id >= pg_snapshot_xmin($1::TEXT::PG_SNAPSHOT)
          AND NOT pg_visible_in_snapshot(event.transaction_id, $1::TEXT::PG_SNAPSHOT)
          AND event.transaction_id < pg_snapshot_xmax(pg_current_snapshot())
          AND (event.event_type NOT IN ('chat.line','chat.edited','chat.reactions') OR line.id IS NOT NULL)
          AND (event.chat_line_id IS NULL OR event.event_type = 'chat.line'
               OR channel.id IS NOT NULL)
    ) AS event ON event.universe_id IS NOT NULL
    ORDER BY event.event_id";

impl Database {
    /// Starts reading with what is committed from now on.
    pub async fn live_cursor(&self) -> DbResult<LiveCursor> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_one("SELECT pg_current_snapshot()::TEXT AS snapshot", &[])
            .await
            .map(|row| LiveCursor(row.get("snapshot")))
            .map_err(|error| error.to_string())
    }

    /// Everything committed since `cursor`, each event once, and where to go on.
    /// After an error the same cursor can be used again.
    pub async fn read_live_events(
        &self,
        cursor: &LiveCursor,
    ) -> DbResult<(Vec<LiveEvent>, LiveCursor)> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let statement = client
            .prepare_cached(READ_LIVE_EVENTS)
            .await
            .map_err(|error| error.to_string())?;
        let rows = client
            .query(&statement, &[&cursor.0])
            .await
            .map_err(|error| error.to_string())?;
        let next = rows
            .first()
            .map(|row| LiveCursor(row.get("snapshot")))
            .ok_or("reading live events gave no snapshot")?;
        Ok((rows.iter().filter_map(live_event).collect(), next))
    }

    /// Deletes rows that every reader has been able to see for at least
    /// [`LIVE_EVENT_RETENTION_MINUTES`]. Readers are not asked: one that was away
    /// for longer has no open connections, and windows load anew on connecting.
    pub async fn purge_live_events(&self) -> DbResult<u64> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let purge = async {
            let transaction = client.transaction().await?;
            transaction
                .execute("INSERT INTO live_event_horizons DEFAULT VALUES", &[])
                .await?;
            // A restored copy brings moments that have not been here.
            let horizon = transaction
                .query_opt(
                    "SELECT visible::TEXT AS visible FROM live_event_horizons
                     WHERE taken_at <= clock_timestamp() - make_interval(mins => $1)
                       AND pg_snapshot_xmax(visible) <= pg_snapshot_xmax(pg_current_snapshot())
                     ORDER BY taken_at DESC LIMIT 1",
                    &[&LIVE_EVENT_RETENTION_MINUTES],
                )
                .await?;
            let Some(horizon) = horizon else {
                transaction.commit().await?;
                return Ok(0);
            };
            let horizon = horizon.get::<_, String>("visible");
            let deleted = transaction
                .execute(
                    "DELETE FROM live_events
                     WHERE pg_visible_in_snapshot(transaction_id, $1::TEXT::PG_SNAPSHOT)
                        OR transaction_id >= pg_snapshot_xmax(pg_current_snapshot())",
                    &[&horizon],
                )
                .await?;
            transaction
                .execute(
                    "DELETE FROM live_event_horizons WHERE taken_at < (
                         SELECT MAX(taken_at) FROM live_event_horizons
                         WHERE taken_at <= clock_timestamp() - make_interval(mins => $1))",
                    &[&LIVE_EVENT_RETENTION_MINUTES],
                )
                .await?;
            transaction.commit().await?;
            Ok::<_, tokio_postgres::Error>(deleted)
        };
        purge.await.map_err(|error| error.to_string())
    }

    /// Only realtime player sockets use this. A database clock determines
    /// the minute boundary, including across offset changes in civil time.
    pub async fn realtime_play_window(
        &self,
        universe_id: i64,
    ) -> DbResult<(bool, std::time::Duration)> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let start = std::time::Instant::now();
        let row = client
            .query_one(
                "SELECT universe_next_open_at(play_hours,statement_timestamp()) IS NULL,
                    (EXTRACT(EPOCH FROM date_trunc('minute',statement_timestamp()) +
                        interval '1 minute' - statement_timestamp()) * 1000000)::BIGINT
             FROM universes WHERE id=$1",
                &[&universe_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let micros: i64 = row.get(1);
        Ok((
            row.get(0),
            std::time::Duration::from_micros(micros.max(0) as u64).saturating_sub(start.elapsed()),
        ))
    }

    /// Seconds until a session ends by itself. `None` if it is over.
    pub async fn auth_session_seconds_left(&self, session_id: &str) -> DbResult<Option<u64>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                "SELECT CEIL(EXTRACT(EPOCH FROM LEAST(
                            session.expires_at,
                            CASE WHEN NOT users.email_verified THEN users.verification_due_at END
                        ) - now()))::BIGINT AS seconds
                 FROM auth_sessions AS session JOIN users ON users.id = session.user_id
                 WHERE session.session_id = $1 AND session.revoked_at IS NULL
                   AND session.expires_at > now()",
                &[&session_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.and_then(|row| u64::try_from(row.get::<_, i64>("seconds")).ok()))
    }
}

/// `None` for the row that only carries the snapshot.
fn live_event(row: &Row) -> Option<LiveEvent> {
    let id = row.get::<_, Option<i64>>("event_id")?;
    let universe_id = row.get("universe_id");
    let reader_id = row.get::<_, Option<i32>>("reader_id");
    let audience = match (row.get::<_, Option<i32>>("chat_channel_id"), reader_id) {
        (Some(channel_id), _) => LiveAudience::ChatChannel {
            universe_id,
            channel_id,
            members: row.get("members"),
            hidden_from: row.get("hidden_from"),
        },
        (None, Some(user_id)) => LiveAudience::Player {
            universe_id,
            user_id,
        },
        (None, None) => LiveAudience::Universe { universe_id },
    };
    let content = if matches!(
        row.get::<_, &str>("event_type"),
        "chat.line" | "chat.edited"
    ) {
        LiveContent::ChatLine(chat_line(row))
    } else {
        let Json(payload) = row.get("payload");
        LiveContent::Hint(payload)
    };
    Some(LiveEvent {
        id,
        event_type: row.get("event_type"),
        audience,
        content,
        created_at_unix: row.get("created_at_unix"),
    })
}
