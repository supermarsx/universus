//! Figures for the admin pages, counted when asked for (ADM-018, ANA-004).

use serde_json::Value;

use super::cases::universes_of;
use crate::{Database, StaffError, StaffScope};

/// Somebody is online whose session was used in the last five minutes.
pub const ONLINE_SECONDS: i64 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardFigures {
    pub players: i64,
    pub online: i64,
    pub active_today: i64,
    pub registered_today: i64,
    pub banned: i64,
    pub planets: i64,
    pub fleets_in_flight: i64,
    pub fleets_overdue: i64,
    pub fleets_stuck: i64,
    pub orders_open: i64,
    pub orders_overdue: i64,
    pub refunds_owed: i64,
    pub cases_open: i64,
    /// Of all universes: these belong to none.
    pub tasks_waiting: i64,
    pub tasks_overdue: i64,
    pub tasks_failed: i64,
    pub mail_waiting: i64,
    pub mail_dead: i64,
    pub incidents_open: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayFigures {
    pub day: String,
    pub registrations: i64,
    pub active: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthFigures {
    pub month: String,
    pub registrations: i64,
    pub active: i64,
}

/// Of the players who registered at least `days` ago, how many came back that
/// many days after they registered, or later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retention {
    pub days: i32,
    pub registered: i64,
    pub returned: i64,
}

/// Registrations are counted from the accounts. Everything else comes from the
/// stored events, so it covers players who agreed to analytics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerAnalytics {
    pub days: Vec<DayFigures>,
    pub months: Vec<MonthFigures>,
    pub retention: Vec<Retention>,
    pub features: Vec<(String, i64)>,
}

impl Database {
    pub async fn dashboard_figures(
        &self,
        scope: &StaffScope,
    ) -> Result<DashboardFigures, StaffError> {
        let client = self.pool.get().await?;
        // One statement, so that the figures belong together.
        let row = client
            .query_one(
                "WITH members AS (
                    SELECT id, is_banned, created_at FROM users
                    WHERE privacy_erased_at IS NULL AND universe_id IS NOT NULL
                      AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))
                 ), orders AS (
                    SELECT planet_id, moon_id, status, end_time, paused_at, refund_state
                    FROM construction_queue
                    UNION ALL
                    SELECT planet_id, moon_id, status, end_time, paused_at, refund_state
                    FROM shipyard_queue
                    UNION ALL
                    SELECT planet_id, NULL, status, end_time, paused_at, refund_state
                    FROM research_queue
                 ), own_orders AS (
                    SELECT orders.* FROM orders
                    LEFT JOIN planets ON planets.id = orders.planet_id
                    LEFT JOIN moons ON moons.id = orders.moon_id
                    WHERE $1::BIGINT[] IS NULL
                       OR COALESCE(moons.universe_id, planets.universe_id) = ANY($1)
                 ), flying AS (
                    SELECT phase_due_at, failed_attempts FROM fleets
                    WHERE status IN ('outbound', 'holding', 'returning')
                      AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))
                 )
                 SELECT
                    (SELECT COUNT(*) FROM members) AS players,
                    (SELECT COUNT(DISTINCT user_id) FROM auth_sessions
                     JOIN members ON members.id = user_id
                     WHERE revoked_at IS NULL AND expires_at > now()
                       AND last_used_at > now() - make_interval(secs => $2)) AS online,
                    (SELECT COUNT(DISTINCT user_id) FROM auth_sessions
                     JOIN members ON members.id = user_id
                     WHERE last_used_at > now() - INTERVAL '1 day') AS active_today,
                    (SELECT COUNT(*) FROM members
                     WHERE created_at > now() - INTERVAL '1 day') AS registered_today,
                    (SELECT COUNT(*) FROM members WHERE is_banned) AS banned,
                    (SELECT COUNT(*) FROM planets
                     WHERE $1::BIGINT[] IS NULL OR universe_id = ANY($1)) AS planets,
                    (SELECT COUNT(*) FROM flying) AS fleets_in_flight,
                    (SELECT COUNT(*) FROM flying
                     WHERE phase_due_at < now() - INTERVAL '1 minute') AS fleets_overdue,
                    (SELECT COUNT(*) FROM flying WHERE failed_attempts >= $3) AS fleets_stuck,
                    (SELECT COUNT(*) FROM own_orders
                     WHERE status IN ('queued', 'processing', 'waiting')) AS orders_open,
                    (SELECT COUNT(*) FROM own_orders
                     WHERE status IN ('queued', 'processing') AND paused_at IS NULL
                       AND end_time < now() - INTERVAL '1 minute') AS orders_overdue,
                    (SELECT COUNT(*) FROM own_orders WHERE refund_state = 'owed') AS refunds_owed,
                    (SELECT COUNT(*) FROM moderation_cases
                     WHERE status = 'open'
                       AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))) AS cases_open,
                    (SELECT COUNT(*) FROM scheduled_tasks
                     WHERE completed_at IS NULL AND status <> 'failed') AS tasks_waiting,
                    (SELECT COUNT(*) FROM scheduled_tasks
                     WHERE completed_at IS NULL AND status <> 'failed'
                       AND run_at < now() - INTERVAL '5 minutes') AS tasks_overdue,
                    (SELECT COUNT(*) FROM scheduled_tasks WHERE status = 'failed') AS tasks_failed,
                    (SELECT COUNT(*) FROM communication_outbox
                     WHERE state IN ('pending', 'leased', 'retry')) AS mail_waiting,
                    (SELECT COUNT(*) FROM communication_outbox WHERE state = 'dead') AS mail_dead,
                    (SELECT COUNT(*) FROM status_incidents
                     WHERE status <> 'resolved') AS incidents_open",
                &[
                    &universes_of(scope),
                    &(ONLINE_SECONDS as f64),
                    &crate::fleet::attempts::MAX_FLEET_ATTEMPTS,
                ],
            )
            .await?;
        Ok(DashboardFigures {
            players: row.get("players"),
            online: row.get("online"),
            active_today: row.get("active_today"),
            registered_today: row.get("registered_today"),
            banned: row.get("banned"),
            planets: row.get("planets"),
            fleets_in_flight: row.get("fleets_in_flight"),
            fleets_overdue: row.get("fleets_overdue"),
            fleets_stuck: row.get("fleets_stuck"),
            orders_open: row.get("orders_open"),
            orders_overdue: row.get("orders_overdue"),
            refunds_owed: row.get("refunds_owed"),
            cases_open: row.get("cases_open"),
            tasks_waiting: row.get("tasks_waiting"),
            tasks_overdue: row.get("tasks_overdue"),
            tasks_failed: row.get("tasks_failed"),
            mail_waiting: row.get("mail_waiting"),
            mail_dead: row.get("mail_dead"),
            incidents_open: row.get("incidents_open"),
        })
    }

    /// Days and months are those of UTC. The last day is today.
    pub async fn player_analytics(
        &self,
        scope: &StaffScope,
        days: i32,
    ) -> Result<PlayerAnalytics, StaffError> {
        if !(1..=184).contains(&days) {
            return Err(StaffError::Invalid("days"));
        }
        let universes = universes_of(scope);
        let client = self.pool.get().await?;
        let by_day = client
            .query(
                "WITH days AS (
                    SELECT generate_series((now() AT TIME ZONE 'UTC')::DATE - ($2 - 1),
                                           (now() AT TIME ZONE 'UTC')::DATE,
                                           INTERVAL '1 day')::DATE AS day
                 )
                 SELECT to_char(day, 'YYYY-MM-DD') AS day,
                        (SELECT COUNT(*) FROM users
                         WHERE created_at::DATE = day AND universe_id IS NOT NULL
                           AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))) AS registrations,
                        (SELECT COUNT(DISTINCT events.pseudonym) FROM analytics_events AS events
                         JOIN analytics_pseudonyms AS people USING (pseudonym)
                         JOIN users ON users.id = people.user_id
                         WHERE events.created_at >= day::TIMESTAMP AT TIME ZONE 'UTC'
                           AND events.created_at < (day + 1)::TIMESTAMP AT TIME ZONE 'UTC'
                           AND ($1::BIGINT[] IS NULL OR users.universe_id = ANY($1))) AS active
                 FROM days ORDER BY days.day",
                &[&universes, &days],
            )
            .await?;
        let by_month = client
            .query(
                "WITH months AS (
                    SELECT generate_series(
                        date_trunc('month', now() AT TIME ZONE 'UTC') - INTERVAL '5 months',
                        date_trunc('month', now() AT TIME ZONE 'UTC'),
                        INTERVAL '1 month') AS month
                 )
                 SELECT to_char(month, 'YYYY-MM') AS month,
                        (SELECT COUNT(*) FROM users
                         WHERE created_at >= month AND created_at < month + INTERVAL '1 month'
                           AND universe_id IS NOT NULL
                           AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))) AS registrations,
                        (SELECT COUNT(DISTINCT events.pseudonym) FROM analytics_events AS events
                         JOIN analytics_pseudonyms AS people USING (pseudonym)
                         JOIN users ON users.id = people.user_id
                         WHERE events.created_at >= month AT TIME ZONE 'UTC'
                           AND events.created_at < (month + INTERVAL '1 month') AT TIME ZONE 'UTC'
                           AND ($1::BIGINT[] IS NULL OR users.universe_id = ANY($1))) AS active
                 FROM months ORDER BY months.month",
                &[&universes],
            )
            .await?;
        let retention = client
            .query(
                "WITH members AS (
                    SELECT id, created_at AT TIME ZONE 'UTC' AS registered_at FROM users
                    WHERE universe_id IS NOT NULL
                      AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))
                      AND EXISTS (SELECT 1 FROM analytics_events
                                  JOIN analytics_pseudonyms AS people USING (pseudonym)
                                  WHERE people.user_id = users.id)
                 )
                 SELECT span.days, COUNT(members.id) AS registered,
                        COUNT(members.id) FILTER (WHERE EXISTS (
                            SELECT 1 FROM analytics_events AS events
                            JOIN analytics_pseudonyms AS people USING (pseudonym)
                            WHERE people.user_id = members.id
                              AND events.created_at
                                  >= members.registered_at + make_interval(days => span.days)
                        )) AS returned
                 FROM (VALUES (1), (7), (30)) AS span (days)
                 LEFT JOIN members
                   ON members.registered_at <= now() - make_interval(days => span.days)
                 GROUP BY span.days ORDER BY span.days",
                &[&universes],
            )
            .await?;
        let features = client
            .query(
                "SELECT events.event_properties->>'feature' AS feature, COUNT(*) AS uses
                 FROM analytics_events AS events
                 JOIN analytics_pseudonyms AS people USING (pseudonym)
                 JOIN users ON users.id = people.user_id
                 WHERE events.event_type = 'feature_used'
                   AND events.event_properties->>'feature' IS NOT NULL
                   AND events.created_at >= now() - make_interval(days => $2)
                   AND ($1::BIGINT[] IS NULL OR users.universe_id = ANY($1))
                 GROUP BY 1 ORDER BY uses DESC, feature LIMIT 100",
                &[&universes, &days],
            )
            .await?;
        Ok(PlayerAnalytics {
            days: by_day
                .iter()
                .map(|row| DayFigures {
                    day: row.get("day"),
                    registrations: row.get("registrations"),
                    active: row.get("active"),
                })
                .collect(),
            months: by_month
                .iter()
                .map(|row| MonthFigures {
                    month: row.get("month"),
                    registrations: row.get("registrations"),
                    active: row.get("active"),
                })
                .collect(),
            retention: retention
                .iter()
                .map(|row| Retention {
                    days: row.get("days"),
                    registered: row.get("registered"),
                    returned: row.get("returned"),
                })
                .collect(),
            features: features
                .iter()
                .map(|row| (row.get("feature"), row.get("uses")))
                .collect(),
        })
    }

    /// State of the scheduler's tasks, by kind, with the last error of each.
    pub async fn task_figures(&self) -> Result<Vec<Value>, StaffError> {
        let client = self.pool.get().await?;
        Ok(client
            .query(
                "SELECT jsonb_build_object(
                    'task', task_type,
                    'waiting', COUNT(*) FILTER (WHERE completed_at IS NULL AND status <> 'failed'),
                    'failed', COUNT(*) FILTER (WHERE status = 'failed'),
                    'lastCompletedAtUnix', EXTRACT(EPOCH FROM MAX(completed_at))::BIGINT,
                    'delaySeconds', COALESCE(GREATEST(0, EXTRACT(EPOCH FROM now()
                        - MIN(run_at) FILTER (WHERE completed_at IS NULL
                                                AND status <> 'failed')))::BIGINT, 0),
                    'lastError', (ARRAY_AGG(last_error ORDER BY updated_at DESC)
                                  FILTER (WHERE last_error IS NOT NULL))[1]) AS entry
                 FROM scheduled_tasks GROUP BY task_type ORDER BY task_type",
                &[],
            )
            .await?
            .iter()
            .map(|row| row.get("entry"))
            .collect())
    }
}
