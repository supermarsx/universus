//! Figures for the admin pages, counted when asked for (ADM-018, ANA-004).

use serde_json::Value;
use tokio_postgres::{IsolationLevel, Row};

use super::cases::universes_of;
use super::small_groups;
use platform_auth::Permission;

use crate::{Database, StaffAccess, StaffError, StaffScope};

/// Online means a session started or received player input in the last five minutes.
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

/// What waits for a staff member. `None`: their roles do not show it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaffWaiting {
    pub cases: Option<i64>,
    pub anticheat_cases: Option<i64>,
    pub appeals: Option<i64>,
    /// Privacy requests that need a decision, of their own universe.
    pub privacy_requests: Option<i64>,
    pub fleets_stuck: Option<i64>,
    pub refunds_owed: Option<i64>,
    /// Orders of colonies that are tried again after a fault.
    pub orders_delayed: Option<i64>,
    pub dead_messages: Option<i64>,
    /// Changes an assistant asked for.
    pub mcp_approvals: Option<i64>,
    /// How many others may approve those. With none, own requests only expire.
    pub other_approvers: Option<i64>,
    /// Dark Matter that others want to give and this person may decide on.
    pub grants: Option<i64>,
    /// Their own look at the game of a player that is still open.
    pub view: Option<RunningStaffView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningStaffView {
    pub id: i64,
    pub player_id: i32,
    pub player_name: String,
    pub ends_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayFigures {
    pub day: String,
    pub registrations: i64,
    pub active: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthFigures {
    pub month: String,
    pub registrations: i64,
    pub active: Option<i64>,
}

/// Of the players who registered at least `days` ago, how many came back that
/// many days after they registered, or later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retention {
    pub days: i32,
    pub registered: Option<i64>,
    pub returned: Option<i64>,
}

/// Registrations are counted from the accounts. Everything else comes from the
/// stored events, so it covers players who agreed to analytics, and `None`
/// where it is about too few of them (ANA-003).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerAnalytics {
    pub days: Vec<DayFigures>,
    pub months: Vec<MonthFigures>,
    pub retention: Vec<Retention>,
    /// How often each feature was used in the last [`FEATURE_DAYS`].
    pub features: Vec<(String, Option<i64>)>,
    /// Anonymous views, never unique users or activity estimates.
    pub page_views: Vec<(String, i64)>,
}

/// Always the same period: with a choice, the difference of two answers would
/// be the figure of a few days, and of a few people.
pub const FEATURE_DAYS: i32 = 30;
/// Days that the figures reach back: the longest six months.
const ANALYTICS_DAYS: i32 = 184;

/// Counts players only. Universe 0 holds an entry for people whose account is
/// on another shard, such as visiting staff.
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
                    WHERE privacy_erased_at IS NULL AND universe_id > 0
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
                       AND COALESCE(last_interaction_at, auth_sessions.created_at) > now() - make_interval(secs => $2)) AS online,
                    (SELECT COUNT(DISTINCT user_id) FROM auth_sessions
                     JOIN members ON members.id = user_id
                     WHERE COALESCE(last_interaction_at, auth_sessions.created_at) > now() - INTERVAL '1 day') AS active_today,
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

    /// Of one of several shards: how many requests of assistants wait there for
    /// this person, and how many staff accounts there may approve them. `myself`
    /// only where the account is: elsewhere that number is somebody else.
    pub async fn mcp_waiting(
        &self,
        access: &StaffAccess,
        myself: Option<i32>,
    ) -> Result<(i64, i64), StaffError> {
        let scope = access.scope(Permission::McpApprove);
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT (SELECT COUNT(*) FROM mcp_approvals
                         WHERE status = 'waiting' AND expires_at > now()
                           AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))) AS waiting,
                        (SELECT COUNT(DISTINCT user_id) FROM staff_role_grants
                         WHERE user_id IS DISTINCT FROM $2::INTEGER
                           AND staff_can(user_id, $3, 'mcp:approve')) AS approvers",
                &[
                    &scope.as_ref().and_then(universes_of),
                    &myself,
                    &access.universe_id,
                ],
            )
            .await?;
        Ok((row.get("waiting"), row.get("approvers")))
    }

    /// Counts only, and only what the roles show, so nothing private is read.
    pub async fn staff_waiting(&self, access: &StaffAccess) -> Result<StaffWaiting, StaffError> {
        let scope = |permission| {
            let scope = access.scope(permission);
            (scope.is_some(), scope.as_ref().and_then(universes_of))
        };
        let reports = scope(Permission::ReportsRead);
        let privacy = access.allows_in(Permission::PrivacyRead, access.universe_id);
        let fleets = scope(Permission::FleetManage);
        let refunds = scope(Permission::GameResources);
        let mail = access.scope(Permission::MonitoringRead).is_some();
        let approvals = scope(Permission::McpApprove);
        let grants = scope(super::grants::DECIDE);
        let client = self.pool.get().await?;
        let row = client
            .query_one(
                "WITH orders AS (
                    SELECT planet_id, moon_id, refund_state, status, attempts, next_attempt_at
                    FROM construction_queue
                    UNION ALL
                    SELECT planet_id, moon_id, refund_state, status, attempts, next_attempt_at
                    FROM shipyard_queue
                    UNION ALL
                    SELECT planet_id, NULL, refund_state, status, attempts, next_attempt_at
                    FROM research_queue
                 )
                 SELECT
                    CASE WHEN $1 THEN (SELECT COUNT(*) FROM moderation_cases
                        WHERE status = 'open' AND subject_kind <> 'anticheat'
                          AND ($2::BIGINT[] IS NULL OR universe_id = ANY($2))) END AS cases,
                    CASE WHEN $1 THEN (SELECT COUNT(*) FROM moderation_cases
                        WHERE status = 'open' AND subject_kind = 'anticheat'
                          AND ($2::BIGINT[] IS NULL OR universe_id = ANY($2))) END AS anticheat,
                    CASE WHEN $1 THEN (SELECT COUNT(*) FROM ban_appeals
                        WHERE status = 'open'
                          AND ($2::BIGINT[] IS NULL OR universe_id = ANY($2))) END AS appeals,
                    CASE WHEN $3 THEN (SELECT COUNT(*) FROM gdpr_requests
                        WHERE universe_id = $4 AND NOT legal_hold_active
                          AND (status = 'in_review' OR (request_type = 'erasure'
                               AND status = 'cooling_off' AND cooling_off_until <= now()))
                        ) END AS privacy,
                    CASE WHEN $5 THEN (SELECT COUNT(*) FROM fleets
                        WHERE status IN ('outbound', 'holding', 'returning')
                          AND failed_attempts >= $6
                          AND ($7::BIGINT[] IS NULL OR universe_id = ANY($7))) END AS fleets,
                    CASE WHEN $8 THEN (SELECT COUNT(*) FROM orders
                        LEFT JOIN planets ON planets.id = orders.planet_id
                        LEFT JOIN moons ON moons.id = orders.moon_id
                        WHERE orders.refund_state = 'owed' AND ($9::BIGINT[] IS NULL
                          OR COALESCE(moons.universe_id, planets.universe_id) = ANY($9))
                        ) END AS refunds,
                    CASE WHEN $8 THEN (SELECT COUNT(*) FROM orders
                        LEFT JOIN planets ON planets.id = orders.planet_id
                        LEFT JOIN moons ON moons.id = orders.moon_id
                        WHERE orders.status IN ('queued', 'waiting')
                          AND (orders.attempts > 0 OR orders.next_attempt_at IS NOT NULL)
                          AND ($9::BIGINT[] IS NULL
                            OR COALESCE(moons.universe_id, planets.universe_id) = ANY($9))
                        ) END AS delayed,
                    CASE WHEN $10 THEN (SELECT COUNT(*) FROM communication_outbox
                        WHERE state = 'dead') END AS dead,
                    CASE WHEN $11 THEN (SELECT COUNT(*) FROM mcp_approvals
                        WHERE status = 'waiting' AND expires_at > now()
                          AND ($12::BIGINT[] IS NULL OR universe_id = ANY($12))) END AS approvals,
                    CASE WHEN $11 THEN (SELECT COUNT(DISTINCT user_id) FROM staff_role_grants
                        WHERE user_id <> $13 AND staff_can(user_id, $4, 'mcp:approve')
                        ) END AS other_approvers,
                    CASE WHEN $14 THEN (SELECT COUNT(*) FROM staff_grants
                        WHERE status = 'waiting' AND requested_by <> $13
                          AND created_at > now() - make_interval(days => $16)
                          AND ($15::BIGINT[] IS NULL OR universe_id = ANY($15))) END AS grants",
                &[
                    &reports.0,
                    &reports.1,
                    &privacy,
                    &access.universe_id,
                    &fleets.0,
                    &crate::fleet::attempts::MAX_FLEET_ATTEMPTS,
                    &fleets.1,
                    &refunds.0,
                    &refunds.1,
                    &mail,
                    &approvals.0,
                    &approvals.1,
                    &access.user_id,
                    &grants.0,
                    &grants.1,
                    &super::grants::WAITING_DAYS,
                ],
            )
            .await?;
        let view = client
            .query_opt(
                "SELECT staff_view.id, staff_view.user_id, users.username,
                        EXTRACT(EPOCH FROM staff_view.ends_at)::BIGINT AS ends_at
                 FROM staff_views AS staff_view
                 JOIN users ON users.id = staff_view.user_id
                 WHERE staff_view.staff_id = $1 AND staff_view.ended_at IS NULL
                   AND staff_view.ends_at > now()
                 ORDER BY staff_view.started_at DESC, staff_view.id DESC LIMIT 1",
                &[&access.user_id],
            )
            .await?;
        Ok(StaffWaiting {
            cases: row.get("cases"),
            anticheat_cases: row.get("anticheat"),
            appeals: row.get("appeals"),
            privacy_requests: row.get("privacy"),
            fleets_stuck: row.get("fleets"),
            refunds_owed: row.get("refunds"),
            orders_delayed: row.get("delayed"),
            dead_messages: row.get("dead"),
            mcp_approvals: row.get("approvals"),
            other_approvers: row.get("other_approvers"),
            grants: row.get("grants"),
            view: view.map(|row| RunningStaffView {
                id: row.get("id"),
                player_id: row.get("user_id"),
                player_name: row.get("username"),
                ends_at_unix: row.get("ends_at"),
            }),
        })
    }

    /// Days and months are those of UTC. The last day is today.
    pub async fn player_analytics(
        &self,
        scope: &StaffScope,
        days: i32,
    ) -> Result<PlayerAnalytics, StaffError> {
        if !(1..=ANALYTICS_DAYS).contains(&days) {
            return Err(StaffError::Invalid("days"));
        }
        let universes = universes_of(scope);
        let mut client = self.pool.get().await?;
        // One view of the data and one moment: what is withheld is decided from
        // figures that belong together.
        let client = client
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await?;
        // All days, also if fewer are asked for: the months are judged by them.
        let by_day = client
            .query(
                "WITH days AS (
                    SELECT generate_series((now() AT TIME ZONE 'UTC')::DATE - ($2 - 1),
                                           (now() AT TIME ZONE 'UTC')::DATE,
                                           INTERVAL '1 day')::DATE AS day
                 ), registered AS (
                    SELECT created_at::DATE AS day, COUNT(*) AS players FROM users
                    WHERE created_at >= (SELECT MIN(day) FROM days) AND universe_id > 0
                      AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))
                    GROUP BY 1
                 ), active AS (
                    SELECT (events.created_at AT TIME ZONE 'UTC')::DATE AS day,
                           COUNT(DISTINCT events.pseudonym) AS players
                    FROM analytics_events AS events
                    JOIN analytics_pseudonyms AS people USING (pseudonym)
                    JOIN users ON users.id = people.user_id
                    WHERE events.created_at
                              >= (SELECT MIN(day) FROM days)::TIMESTAMP AT TIME ZONE 'UTC'
                      AND ($1::BIGINT[] IS NULL OR users.universe_id = ANY($1))
                    GROUP BY 1
                 )
                 SELECT to_char(days.day, 'YYYY-MM-DD') AS day,
                        COALESCE(registered.players, 0) AS registrations,
                        COALESCE(active.players, 0) AS active
                 FROM days LEFT JOIN registered USING (day) LEFT JOIN active USING (day)
                 ORDER BY days.day",
                &[&universes, &ANALYTICS_DAYS],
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
                           AND universe_id > 0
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
                    WHERE universe_id > 0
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
        let page_views = client.query(
            "SELECT page, SUM(views)::BIGINT AS views FROM analytics_page_counts
             WHERE day BETWEEN (now() AT TIME ZONE 'UTC')::DATE - ($2 - 1) AND (now() AT TIME ZONE 'UTC')::DATE
               AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))
             GROUP BY page ORDER BY views DESC, page", &[&universes,&FEATURE_DAYS]
        ).await?.iter().map(|row| (row.get("page"),row.get("views"))).collect();
        let features = client
            .query(
                "SELECT events.event_properties->>'feature' AS feature, COUNT(*) AS uses,
                        COUNT(DISTINCT events.pseudonym) AS players
                 FROM analytics_events AS events
                 JOIN analytics_pseudonyms AS people USING (pseudonym)
                 JOIN users ON users.id = people.user_id
                 WHERE events.event_type = 'feature_used'
                   AND events.event_properties->>'feature' IS NOT NULL
                   AND events.created_at >= now() - make_interval(days => $2)
                   AND ($1::BIGINT[] IS NULL OR users.universe_id = ANY($1))
                 GROUP BY 1 ORDER BY uses DESC, feature LIMIT 100",
                &[&universes, &FEATURE_DAYS],
            )
            .await?;
        // The order must not say which of two withheld features was used more.
        let mut features: Vec<(String, Option<i64>)> = features
            .iter()
            .map(|row| {
                let shown = small_groups::large_enough(row.get("players"));
                (row.get("feature"), shown.map(|_| row.get("uses")))
            })
            .collect();
        features.sort_by(|left, right| (right.1, &left.0).cmp(&(left.1, &right.0)));
        let day_of = |row: &Row| row.get::<_, String>("day");
        let active_on = |month: &str| -> Vec<i64> {
            by_day
                .iter()
                .filter(|row| day_of(row).starts_with(month))
                .map(|row| row.get("active"))
                .collect()
        };
        let spans: Vec<(i64, i64)> = retention
            .iter()
            .map(|row| (row.get("registered"), row.get("returned")))
            .collect();
        Ok(PlayerAnalytics {
            days: by_day[by_day.len() - days as usize..]
                .iter()
                .map(|row| DayFigures {
                    day: day_of(row),
                    registrations: row.get("registrations"),
                    active: small_groups::large_enough(row.get("active")),
                })
                .collect(),
            months: by_month
                .iter()
                .map(|row| {
                    let month: String = row.get("month");
                    MonthFigures {
                        registrations: row.get("registrations"),
                        active: small_groups::month_beside_days(
                            row.get("active"),
                            &active_on(&month),
                        ),
                        month,
                    }
                })
                .collect(),
            retention: retention
                .iter()
                .zip(small_groups::retention(&spans))
                .map(|(row, (registered, returned))| Retention {
                    days: row.get("days"),
                    registered,
                    returned,
                })
                .collect(),
            features,
            page_views,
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
