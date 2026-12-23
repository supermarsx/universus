//! Analytics events and usage totals.
//!
//! An event is stored only while the player consents to analytics: a granted,
//! unexpired `privacy_consents` row with purpose `analytics` and channel `all`.
//! It holds the account number, a type from a fixed list and a few properties
//! of fixed shape. There is no free text, address, browser or session in it.

use std::fmt;

use serde_json::{json, Map, Value};
use tokio_postgres::types::Json;

use crate::{Database, DbResult};

/// Purpose under which consent for optional analytics is stored.
pub const ANALYTICS_CONSENT_PURPOSE: &str = "analytics";
pub const ANALYTICS_QUEUE_NAME: &str = "analytics_events";
pub const ANALYTICS_EVENT_TYPES: &[&str] = &["session_start", "page_view", "feature_used"];
/// Longest period of [`Database::analytics_usage`]: six months.
pub const ANALYTICS_USAGE_MAX_DAYS: i32 = 184;

const MAX_DURATION_MS: u64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsEventError(&'static str);

impl fmt::Display for AnalyticsEventError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for AnalyticsEventError {}

/// The queue with the events of one shard. The first keeps the plain name.
pub fn analytics_queue_of_shard(queue_name: &str, shard_id: &str, first: bool) -> String {
    if first {
        queue_name.to_string()
    } else {
        format!("{queue_name}.{shard_id}")
    }
}

/// A checked event. Both ways to make one apply the same rules, so what the
/// queue delivers is no less strict than what the API accepts.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyticsEvent {
    event_id: String,
    universe_id: i64,
    user_id: i32,
    event_type: String,
    properties: Value,
    occurred_at_unix: i64,
}

impl AnalyticsEvent {
    pub fn universe_id(&self) -> i64 {
        self.universe_id
    }

    /// A new event, happening now.
    pub fn new(
        universe_id: i64,
        user_id: i32,
        event_type: &str,
        properties: Option<&Value>,
    ) -> Result<Self, AnalyticsEventError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as i64);
        Self::checked(
            random_event_id(),
            universe_id,
            user_id,
            event_type,
            properties,
            now,
        )
    }

    pub fn event_id(&self) -> &str {
        &self.event_id
    }

    pub fn event_type(&self) -> &str {
        &self.event_type
    }

    /// The body of the queue message.
    pub fn to_message(&self) -> Vec<u8> {
        json!({
            "eventId": self.event_id,
            "universeId": self.universe_id,
            "userId": self.user_id,
            "eventType": self.event_type,
            "properties": self.properties,
            "occurredAt": self.occurred_at_unix,
        })
        .to_string()
        .into_bytes()
    }

    pub fn from_message(body: &[u8]) -> Result<Self, AnalyticsEventError> {
        let message: Value =
            serde_json::from_slice(body).map_err(|_| AnalyticsEventError("not valid JSON"))?;
        let event_id = message["eventId"]
            .as_str()
            .filter(|id| is_uuid(id))
            .ok_or(AnalyticsEventError("eventId is not a UUID"))?;
        let universe_id = message["universeId"]
            .as_i64()
            .ok_or(AnalyticsEventError("universeId is missing"))?;
        let user_id = message["userId"]
            .as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .ok_or(AnalyticsEventError("userId is missing"))?;
        let event_type = message["eventType"]
            .as_str()
            .ok_or(AnalyticsEventError("eventType is missing"))?;
        // The upper bound keeps the value inside PostgreSQL's range.
        let occurred_at_unix = message["occurredAt"]
            .as_i64()
            .filter(|at| (0..=253_402_300_799).contains(at))
            .ok_or(AnalyticsEventError("occurredAt is missing"))?;
        Self::checked(
            event_id.to_string(),
            universe_id,
            user_id,
            event_type,
            message.get("properties"),
            occurred_at_unix,
        )
    }

    fn checked(
        event_id: String,
        universe_id: i64,
        user_id: i32,
        event_type: &str,
        properties: Option<&Value>,
        occurred_at_unix: i64,
    ) -> Result<Self, AnalyticsEventError> {
        if universe_id <= 0 || user_id <= 0 {
            return Err(AnalyticsEventError("universe or user id is invalid"));
        }
        if !ANALYTICS_EVENT_TYPES.contains(&event_type) {
            return Err(AnalyticsEventError("eventType is not known"));
        }
        Ok(Self {
            event_id,
            universe_id,
            user_id,
            event_type: event_type.to_string(),
            properties: checked_properties(properties)?,
            occurred_at_unix,
        })
    }
}

/// Unknown properties are refused and not dropped, so that a caller notices.
fn checked_properties(properties: Option<&Value>) -> Result<Value, AnalyticsEventError> {
    let mut kept = Map::new();
    let given = match properties {
        None | Some(Value::Null) => return Ok(Value::Object(kept)),
        Some(Value::Object(given)) => given,
        Some(_) => return Err(AnalyticsEventError("properties must be an object")),
    };
    for (key, value) in given {
        let checked = match key.as_str() {
            "path" => value.as_str().and_then(page_of).map(Value::from),
            "feature" => value.as_str().filter(|text| is_slug(text)).map(Value::from),
            "durationMs" => value
                .as_u64()
                .filter(|duration| *duration <= MAX_DURATION_MS)
                .map(Value::from),
            _ => return Err(AnalyticsEventError("property is not known")),
        };
        kept.insert(
            key.clone(),
            checked.ok_or(AnalyticsEventError("property has an invalid value"))?,
        );
    }
    Ok(Value::Object(kept))
}

/// The page without what follows it: later segments and the query can name
/// players, planets or searches.
fn page_of(path: &str) -> Option<String> {
    let rest = path.strip_prefix('/')?;
    let page = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (page.is_empty() || is_slug(page)).then(|| format!("/{page}"))
}

fn is_slug(text: &str) -> bool {
    (1..=50).contains(&text.len())
        && text
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// A random UUID, version 4.
fn random_event_id() -> String {
    let bits = (rand::random::<u128>() & !(0xf << 76) & !(0x3 << 62)) | (0x4 << 76) | (0x2 << 62);
    let hex = format!("{bits:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnalyticsStoreResult {
    pub stored: u64,
    /// Already stored by an earlier delivery.
    pub duplicates: u64,
    /// The player does not consent (any more), or the account is restricted.
    pub refused: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsUsageRow {
    pub event_type: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsDayRow {
    /// `YYYY-MM-DD`, UTC.
    pub day: String,
    pub events: i64,
    pub active_users: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsUsage {
    pub total_events: i64,
    /// Players who consent. Events that were detached from their player count
    /// as events only.
    pub active_users: i64,
    pub by_type: Vec<AnalyticsUsageRow>,
    pub by_day: Vec<AnalyticsDayRow>,
}

impl Database {
    /// The player's universe if analytics may be collected, otherwise `None`.
    pub async fn analytics_consent(&self, user_id: i32) -> DbResult<Option<i64>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                "SELECT users.universe_id
                 FROM users
                 JOIN privacy_consents AS consents
                   ON consents.universe_id = users.universe_id
                  AND consents.user_id = users.id
                 WHERE users.id = $1
                   AND users.privacy_restriction_active = FALSE
                   AND users.privacy_erasure_pending = FALSE
                   AND consents.purpose = $2
                   AND consents.channel = 'all'
                   AND consents.status = 'granted'
                   AND consents.lawful_basis = 'consent'
                   AND (consents.expires_at IS NULL OR consents.expires_at > now())",
                &[&user_id, &ANALYTICS_CONSENT_PURPOSE],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.map(|row| row.get("universe_id")))
    }

    /// Store events in one statement: all or, on an error, none. Consent is
    /// checked again here, because an event can wait in the queue. The lock on
    /// the consent makes a withdrawal either precede the insert or detach it.
    /// The database replaces the account number by the person's pseudonym.
    pub async fn store_analytics_events(
        &self,
        events: &[AnalyticsEvent],
    ) -> DbResult<AnalyticsStoreResult> {
        if events.is_empty() {
            return Ok(AnalyticsStoreResult::default());
        }
        let ids: Vec<&str> = events.iter().map(|event| event.event_id.as_str()).collect();
        let universes: Vec<i64> = events.iter().map(|event| event.universe_id).collect();
        let users: Vec<i32> = events.iter().map(|event| event.user_id).collect();
        let types: Vec<&str> = events
            .iter()
            .map(|event| event.event_type.as_str())
            .collect();
        let properties: Vec<Json<&Value>> =
            events.iter().map(|event| Json(&event.properties)).collect();
        let times: Vec<i64> = events.iter().map(|event| event.occurred_at_unix).collect();
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "WITH incoming AS (
                    SELECT * FROM unnest(
                        $1::TEXT[], $2::BIGINT[], $3::INTEGER[],
                        $4::TEXT[], $5::JSONB[], $6::BIGINT[]
                    ) AS event (event_id, universe_id, user_id, event_type, properties, occurred_at)
                 ), allowed AS (
                    SELECT incoming.*
                    FROM incoming
                    JOIN users ON users.id = incoming.user_id
                              AND users.universe_id = incoming.universe_id
                    JOIN privacy_consents AS consents
                      ON consents.universe_id = users.universe_id
                     AND consents.user_id = users.id
                    WHERE users.privacy_restriction_active = FALSE
                      AND users.privacy_erasure_pending = FALSE
                      AND consents.purpose = $7
                      AND consents.channel = 'all'
                      AND consents.status = 'granted'
                      AND consents.lawful_basis = 'consent'
                      AND (consents.expires_at IS NULL OR consents.expires_at > now())
                    FOR SHARE OF consents
                 ), stored AS (
                    INSERT INTO analytics_events
                        (event_id, user_id, event_type, event_properties, created_at)
                    SELECT event_id::UUID, user_id, event_type, properties,
                           LEAST(to_timestamp(occurred_at), now())
                    FROM allowed
                    ON CONFLICT (event_id) DO NOTHING
                    RETURNING 1
                 )
                 SELECT (SELECT COUNT(*) FROM allowed) AS allowed,
                        (SELECT COUNT(*) FROM stored) AS stored",
                &[
                    &ids,
                    &universes,
                    &users,
                    &types,
                    &properties,
                    &times,
                    &ANALYTICS_CONSENT_PURPOSE,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        let allowed = row.get::<_, i64>("allowed") as u64;
        let stored = row.get::<_, i64>("stored") as u64;
        Ok(AnalyticsStoreResult {
            stored,
            duplicates: allowed - stored,
            refused: events.len() as u64 - allowed,
        })
    }

    pub async fn analytics_usage(&self, days: i32) -> DbResult<AnalyticsUsage> {
        if !(1..=ANALYTICS_USAGE_MAX_DAYS).contains(&days) {
            return Err(format!("days must be 1 to {ANALYTICS_USAGE_MAX_DAYS}"));
        }
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let total = client
            .query_one(
                "SELECT COUNT(*) AS total_events, COUNT(DISTINCT pseudonym) AS active_users
                 FROM analytics_events
                 WHERE created_at >= now() - make_interval(days => $1)",
                &[&days],
            )
            .await
            .map_err(|error| error.to_string())?;
        let by_type = client
            .query(
                "SELECT event_type, COUNT(*) AS count
                 FROM analytics_events
                 WHERE created_at >= now() - make_interval(days => $1)
                 GROUP BY event_type
                 ORDER BY count DESC, event_type ASC",
                &[&days],
            )
            .await
            .map_err(|error| error.to_string())?;
        let by_day = client
            .query(
                "SELECT to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS day,
                        COUNT(*) AS events, COUNT(DISTINCT pseudonym) AS active_users
                 FROM analytics_events
                 WHERE created_at >= now() - make_interval(days => $1)
                 GROUP BY day
                 ORDER BY day ASC",
                &[&days],
            )
            .await
            .map_err(|error| error.to_string())?;

        Ok(AnalyticsUsage {
            total_events: total.get("total_events"),
            active_users: total.get("active_users"),
            by_type: by_type
                .iter()
                .map(|row| AnalyticsUsageRow {
                    event_type: row.get("event_type"),
                    count: row.get("count"),
                })
                .collect(),
            by_day: by_day
                .iter()
                .map(|row| AnalyticsDayRow {
                    day: row.get("day"),
                    events: row.get("events"),
                    active_users: row.get("active_users"),
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_types_and_properties_of_fixed_shape_are_accepted() {
        let event = |event_type: &str, properties: Value| {
            AnalyticsEvent::new(1, 7, event_type, Some(&properties))
        };
        assert!(event(
            "feature_used",
            json!({ "feature": "fleet-send", "durationMs": 120 })
        )
        .is_ok());
        assert!(event("page_view", Value::Null).is_ok());
        for (event_type, properties) in [
            ("user_typed", json!({})),
            ("", json!({})),
            ("page_view", json!("text")),
            ("page_view", json!({ "email": "a@example.com" })),
            ("page_view", json!({ "message": "hello" })),
            ("page_view", json!({ "path": "overview" })),
            ("page_view", json!({ "path": "/a@example.com" })),
            (
                "feature_used",
                json!({ "feature": "Dear Bob, attack at noon" }),
            ),
            ("feature_used", json!({ "feature": "a".repeat(51) })),
            ("feature_used", json!({ "durationMs": -1 })),
        ] {
            assert!(
                event(event_type, properties.clone()).is_err(),
                "{properties}"
            );
        }
        assert!(AnalyticsEvent::new(0, 7, "page_view", None).is_err());
        assert!(AnalyticsEvent::new(1, 0, "page_view", None).is_err());
    }

    /// Queued by the build of 2026-12-22. Such messages may wait while a new
    /// version is installed.
    #[test]
    fn messages_of_older_builds_are_read_and_written_the_same() {
        for body in [
            r#"{"eventId":"86b4f8cb-5bb9-4758-b445-ae56f98cdfcf","eventType":"feature_used","occurredAt":1797980686,"properties":{"durationMs":120,"feature":"fleet-send"},"universeId":1,"userId":7}"#,
            r#"{"eventId":"c0f52382-05f1-4497-84b5-93a8bbf847a4","eventType":"page_view","occurredAt":1797980686,"properties":{"path":"/galaxy"},"universeId":1,"userId":7}"#,
        ] {
            let event = AnalyticsEvent::from_message(body.as_bytes()).unwrap();
            assert_eq!(event.to_message(), body.as_bytes());
        }
    }

    #[test]
    fn a_path_is_reduced_to_its_page() {
        for (path, page) in [
            ("/", "/"),
            ("/overview", "/overview"),
            ("/users/Commander", "/users"),
            ("/galaxy?search=Bob", "/galaxy"),
            ("/planets/17#fleet", "/planets"),
        ] {
            let event =
                AnalyticsEvent::new(1, 7, "page_view", Some(&json!({ "path": path }))).unwrap();
            assert_eq!(event.properties, json!({ "path": page }));
        }
    }

    #[test]
    fn messages_round_trip_and_are_checked_again() {
        let event =
            AnalyticsEvent::new(1, 7, "page_view", Some(&json!({ "path": "/fleet" }))).unwrap();
        assert!(is_uuid(event.event_id()));
        assert_eq!(event.event_id().as_bytes()[14], b'4');
        assert_eq!(
            AnalyticsEvent::from_message(&event.to_message()).unwrap(),
            event
        );

        let good: Value = serde_json::from_slice(&event.to_message()).unwrap();
        for (key, bad) in [
            ("eventId", json!("1")),
            ("universeId", Value::Null),
            ("userId", json!(5_000_000_000_i64)),
            ("eventType", json!("other")),
            ("properties", json!({ "ip": "192.0.2.1" })),
            ("occurredAt", json!(i64::MAX)),
        ] {
            let mut message = good.clone();
            message[key] = bad;
            assert!(
                AnalyticsEvent::from_message(message.to_string().as_bytes()).is_err(),
                "{key}"
            );
        }
        assert!(AnalyticsEvent::from_message(b"not json").is_err());
        assert!(AnalyticsEvent::from_message(b"[]").is_err());
    }
}
