//! What Prometheus and the admin overview are told about the work in a database
//! (OPS-003, OPS-004, ADM-018), and whether the database can be worked with.
//!
//! The figures are counted when somebody asks. They do not come from the workers
//! that do the work, so they are right when a worker has stopped.

use platform_observability::{Figure, Monitor};
use serde_json::{json, Value};

use crate::{Database, DbResult};

/// The newest step in `database/sql/steps`. A service is not ready while its
/// database has not got that far (OPS-002). A test compares it with the folder.
pub const SCHEMA_VERSION: i32 = 404;
/// How many steps there are. A step with a lower number may arrive after a higher
/// one, so a database can have the newest step and still lack another.
pub const SCHEMA_STEPS: i64 = 274;

/// Something that waits to be done at a certain time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingWork {
    /// fleets, buildings, research, units, missiles, tasks, bots, email, sms,
    /// privacy, payment_notices or refunds.
    pub kind: String,
    pub waiting: i64,
    /// Should have been done more than a minute ago, tasks five minutes. The
    /// same limits as on the dashboard of the admin site.
    pub late: i64,
    /// By how much the oldest is late. 0 while nothing is due.
    pub oldest_seconds: i64,
    /// Tried without success, and tried again later.
    pub failing: i64,
    /// Given up.
    pub dead: i64,
    pub dead_last_hour: i64,
}

/// The state of one database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationFigures {
    pub work: Vec<WaitingWork>,
    /// The gateway confirmed the money and the player has got nothing.
    pub orders_paid_not_credited: i64,
    /// What the daily comparison with the payment gateways found and nobody has
    /// settled.
    pub payment_differences: i64,
    /// Seconds since the last daily comparison that ended. `None` without any.
    pub reconciled_seconds_ago: Option<i64>,
    pub refunds_failed: i64,
    /// Seconds up to which the anti-cheat scan has looked at what happened.
    pub antiabuse_lag_seconds: Option<i64>,
    pub antiabuse_findings_open: i64,
    pub retention_seconds_ago: Option<i64>,
    /// Seconds since the daily deletion of old records last ended, or since
    /// somebody first approved it. `None` while nobody has.
    pub deletion_seconds_ago: Option<i64>,
    /// Tables that its newest run could not work off.
    pub deletion_failures: i64,
    /// Privacy requests without an answer after their due date (PRV-018).
    pub privacy_requests_overdue: i64,
    pub connections: i64,
    pub connections_allowed: i64,
    pub size_bytes: i64,
}

/// Every part must find its rows by an index, however many are done already. The
/// outbox names its states one by one, because PostgreSQL then joins its three
/// partial indexes; with one list it reads the whole table.
const WORK: &str = "WITH work AS (
        SELECT 'fleets' AS kind, COUNT(*) AS waiting,
               COUNT(*) FILTER (WHERE phase_due_at < now() - INTERVAL '1 minute'
                                  AND NOT universe_is_held(universe_id)) AS late,
               MIN(phase_due_at) FILTER (WHERE phase_due_at < now()
                                  AND NOT universe_is_held(universe_id)) AS oldest,
               COUNT(*) FILTER (WHERE failed_attempts > 0) AS failing,
               0::BIGINT AS dead, 0::BIGINT AS dead_last_hour
        FROM fleets WHERE status IN ('outbound', 'holding', 'returning')
        UNION ALL
        SELECT 'missiles', COUNT(*),
               COUNT(*) FILTER (WHERE arrives_at < now() - INTERVAL '1 minute'
                                  AND NOT universe_is_held(universe_id)),
               MIN(arrives_at) FILTER (WHERE arrives_at < now()
                                  AND NOT universe_is_held(universe_id)),
               COUNT(*) FILTER (WHERE failed_attempts > 0), 0, 0
        FROM missile_attacks WHERE status = 'in_flight'
        UNION ALL
        SELECT kind, COUNT(*) FILTER (WHERE status = 'queued'),
               COUNT(*) FILTER (WHERE is_due AND due_at < now() - INTERVAL '1 minute'),
               MIN(due_at) FILTER (WHERE is_due),
               COUNT(*) FILTER (WHERE has_failed), 0, 0
        FROM (
            SELECT queue.*,
                   status = 'queued' AND paused_at IS NULL AND due_at < now()
                   AND NOT EXISTS (
                       SELECT 1 FROM planets
                       WHERE planets.id = COALESCE(queue.planet_id, (
                                 SELECT moons.planet_id FROM moons WHERE moons.id = queue.moon_id))
                         AND universe_is_held(planets.universe_id)) AS is_due,
                   refund_state = 'owed' OR next_attempt_at IS NOT NULL AS has_failed
            FROM (
                SELECT 'buildings' AS kind, planet_id, moon_id, status, paused_at, refund_state,
                       next_attempt_at, end_time::TIMESTAMPTZ AS due_at
                FROM construction_queue WHERE status = 'queued' OR refund_state = 'owed'
                UNION ALL
                SELECT 'research', planet_id, NULL, status, paused_at, refund_state,
                       next_attempt_at, end_time::TIMESTAMPTZ
                FROM research_queue WHERE status = 'queued' OR refund_state = 'owed'
                UNION ALL
                SELECT 'units', planet_id, moon_id, status, paused_at, refund_state,
                       next_attempt_at, end_time::TIMESTAMPTZ
                FROM shipyard_queue WHERE status = 'queued' OR refund_state = 'owed'
            ) AS queue
        ) AS orders GROUP BY kind
        UNION ALL
        SELECT 'tasks', COUNT(*) FILTER (WHERE status <> 'failed'),
               COUNT(*) FILTER (WHERE status <> 'failed'
                                  AND run_at < now() - INTERVAL '5 minutes'),
               MIN(run_at) FILTER (WHERE status <> 'failed' AND run_at < now()),
               COUNT(*) FILTER (WHERE status = 'retry'),
               COUNT(*) FILTER (WHERE status = 'failed'),
               COUNT(*) FILTER (WHERE status = 'failed'
                                  AND updated_at > now() - INTERVAL '1 hour')
        FROM scheduled_tasks WHERE status IN ('queued', 'retry', 'running', 'failed')
        UNION ALL
        SELECT channel, COUNT(*) FILTER (WHERE state <> 'dead'),
               COUNT(*) FILTER (WHERE state IN ('pending', 'retry')
                                  AND available_at < now() - INTERVAL '1 minute'),
               MIN(available_at) FILTER (WHERE state IN ('pending', 'retry')
                                  AND available_at < now()),
               COUNT(*) FILTER (WHERE state = 'retry'),
               COUNT(*) FILTER (WHERE state = 'dead'),
               COUNT(*) FILTER (WHERE state = 'dead'
                                  AND updated_at > now() - INTERVAL '1 hour')
        FROM communication_outbox
        WHERE state IN ('pending', 'retry') OR state = 'leased' OR state = 'dead'
        GROUP BY channel
        UNION ALL
        SELECT 'privacy', COUNT(*) FILTER (WHERE status <> 'dead'),
               COUNT(*) FILTER (WHERE status IN ('pending', 'retry')
                                  AND available_at < now() - INTERVAL '1 minute'),
               MIN(available_at) FILTER (WHERE status IN ('pending', 'retry')
                                  AND available_at < now()),
               COUNT(*) FILTER (WHERE status = 'retry'),
               COUNT(*) FILTER (WHERE status = 'dead'),
               COUNT(*) FILTER (WHERE status = 'dead'
                                  AND updated_at > now() - INTERVAL '1 hour')
        FROM privacy_outbox WHERE status IN ('pending', 'retry', 'processing', 'dead')
        UNION ALL
        SELECT 'bots', COUNT(*),
               COUNT(*) FILTER (WHERE bot.next_turn_at < now() - INTERVAL '1 minute'
                                  AND plays),
               MIN(bot.next_turn_at) FILTER (WHERE bot.next_turn_at < now() AND plays),
               COUNT(*) FILTER (WHERE bot.failures > 0 AND plays), 0, 0
        FROM bots AS bot
        JOIN users ON users.id = bot.user_id
        JOIN universes ON universes.id = users.universe_id
        CROSS JOIN LATERAL (
            SELECT NOT universes.bots_paused AND NOT universe_is_held(universes.id)
                   AND COALESCE(universes.game_settings ->> 'bots.enabled', 'true') = 'true'
                   AND EXISTS (SELECT 1 FROM config_parameters
                               WHERE parameter_key = 'bots.enabled' AND current_value = 'true')
                   AS plays
        ) AS settings
        WHERE bot.state = 'active'
        UNION ALL
        SELECT 'payment_notices', COUNT(*),
               COUNT(*) FILTER (WHERE received_at < now() - INTERVAL '1 minute'),
               MIN(received_at), COUNT(*) FILTER (WHERE attempts > 1), 0, 0
        FROM payment_events WHERE processed_at IS NULL
        UNION ALL
        SELECT 'refunds', COUNT(*),
               COUNT(*) FILTER (WHERE created_at < now() - INTERVAL '1 minute'),
               MIN(created_at), COUNT(*) FILTER (WHERE attempts > 1), 0, 0
        FROM payment_refunds WHERE state = 'requested'
     )
     SELECT kinds.kind, COALESCE(waiting, 0) AS waiting, COALESCE(late, 0) AS late,
            COALESCE(GREATEST(0, EXTRACT(EPOCH FROM now() - oldest)), 0)::BIGINT AS oldest_seconds,
            COALESCE(failing, 0) AS failing, COALESCE(dead, 0) AS dead,
            COALESCE(dead_last_hour, 0) AS dead_last_hour
     FROM unnest(ARRAY['fleets', 'buildings', 'research', 'units', 'missiles', 'tasks', 'bots',
                       'email', 'sms', 'privacy', 'payment_notices', 'refunds'])
          WITH ORDINALITY AS kinds (kind, place)
     LEFT JOIN work ON work.kind = kinds.kind
     ORDER BY kinds.place";

const REST: &str = "SELECT
        (SELECT COUNT(*) FROM payment_orders WHERE status = 'paid' AND credited = 0
            AND NOT EXISTS (SELECT FROM payment_gifts g WHERE g.order_id = payment_orders.id
                             AND g.mode = 'code' AND g.recipient_id IS NULL))
            AS orders_paid_not_credited,
        (SELECT COUNT(*) FROM payment_differences WHERE resolved_at IS NULL)
            AS payment_differences,
        (SELECT EXTRACT(EPOCH FROM now() - MAX(finished_at))::BIGINT
         FROM payment_reconciliations) AS reconciled_seconds_ago,
        (SELECT COUNT(*) FROM payment_refunds WHERE state = 'failed') AS refunds_failed,
        (SELECT EXTRACT(EPOCH FROM now() - MAX(looked_at))::BIGINT
         FROM antiabuse_scan_state) AS antiabuse_lag_seconds,
        (SELECT COUNT(*) FROM antiabuse_findings WHERE verdict IS NULL)
            AS antiabuse_findings_open,
        (SELECT EXTRACT(EPOCH FROM now() - MAX(created_at))::BIGINT
         FROM privacy_retention_runs WHERE actor_type = 'system') AS retention_seconds_ago,
        (SELECT EXTRACT(EPOCH FROM now() - GREATEST(
                    MIN(approved_at), (SELECT MAX(finished_at) FROM retention_runs)))::BIGINT
         FROM retention_approvals) AS deletion_seconds_ago,
        (SELECT COUNT(*) FROM retention_run_counts
         WHERE run_on = (SELECT MAX(run_on) FROM retention_runs) AND last_error IS NOT NULL)
            AS deletion_failures,
        (SELECT COUNT(*) FROM gdpr_requests
         WHERE status NOT IN ('completed', 'cancelled', 'rejected')
           AND privacy_request_is_overdue(due_at, status, legal_hold_active))
            AS privacy_requests_overdue,
        (SELECT COUNT(*) FROM pg_stat_activity WHERE datname = current_database())
            AS connections,
        current_setting('max_connections')::BIGINT AS connections_allowed,
        pg_database_size(current_database()) AS size_bytes";

impl Database {
    /// Whether every step this program was built with has been applied.
    pub async fn schema_ready(&self) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT COALESCE(MAX(version), 0)::INTEGER AS version,
                        COUNT(*) FILTER (WHERE version <= $1::INTEGER) AS steps
                 FROM universus_schema_migrations",
                &[&SCHEMA_VERSION],
            )
            .await
            .map_err(|error| error.to_string())?;
        let version: i32 = row.get("version");
        if version < SCHEMA_VERSION {
            return Err(format!(
                "the database is at step {version}, this program needs step {SCHEMA_VERSION}"
            ));
        }
        let steps: i64 = row.get("steps");
        if steps < SCHEMA_STEPS {
            return Err(format!(
                "the database has {steps} of the {SCHEMA_STEPS} steps up to {SCHEMA_VERSION}: \
                 run the migrations again, they apply what is missing"
            ));
        }
        Ok(())
    }

    /// The database as something a service cannot do without, and its pool.
    pub fn monitor(&self) -> Monitor {
        let (ping, schema, pool) = (self.clone(), self.clone(), self.clone());
        Monitor::new()
            .needs("database", move || {
                let database = ping.clone();
                async move { database.ping().await }
            })
            .needs("schema", move || {
                let database = schema.clone();
                async move { database.schema_ready().await }
            })
            .figures(move || {
                let figures = pool.pool_figures();
                async move { figures }
            })
    }

    fn pool_figures(&self) -> Vec<Figure> {
        let status = self.pool.status();
        let in_use = status.size.saturating_sub(status.available);
        [
            (
                "universus_db_pool_connections_in_use",
                "Connections of this process that work",
                in_use,
            ),
            (
                "universus_db_pool_connections_limit",
                "Connections this process may open",
                status.max_size,
            ),
            (
                "universus_db_pool_waiting",
                "Tasks of this process that wait for a connection",
                status.waiting,
            ),
        ]
        .into_iter()
        .map(|(name, help, value)| Figure {
            name,
            help,
            labels: Vec::new(),
            value: value as f64,
        })
        .collect()
    }

    pub async fn operation_figures(&self) -> DbResult<OperationFigures> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let work = client
            .query(WORK, &[])
            .await
            .map_err(|error| error.to_string())?;
        let rest = client
            .query_one(REST, &[])
            .await
            .map_err(|error| error.to_string())?;
        Ok(OperationFigures {
            work: work
                .iter()
                .map(|row| WaitingWork {
                    kind: row.get("kind"),
                    waiting: row.get("waiting"),
                    late: row.get("late"),
                    oldest_seconds: row.get("oldest_seconds"),
                    failing: row.get("failing"),
                    dead: row.get("dead"),
                    dead_last_hour: row.get("dead_last_hour"),
                })
                .collect(),
            orders_paid_not_credited: rest.get("orders_paid_not_credited"),
            payment_differences: rest.get("payment_differences"),
            reconciled_seconds_ago: rest.get("reconciled_seconds_ago"),
            refunds_failed: rest.get("refunds_failed"),
            antiabuse_lag_seconds: rest.get("antiabuse_lag_seconds"),
            antiabuse_findings_open: rest.get("antiabuse_findings_open"),
            retention_seconds_ago: rest.get("retention_seconds_ago"),
            deletion_seconds_ago: rest.get("deletion_seconds_ago"),
            deletion_failures: rest.get("deletion_failures"),
            privacy_requests_overdue: rest.get("privacy_requests_overdue"),
            connections: rest.get("connections"),
            connections_allowed: rest.get("connections_allowed"),
            size_bytes: rest.get("size_bytes"),
        })
    }
}

impl OperationFigures {
    /// For Prometheus.
    pub fn figures(&self, shard: &str) -> Vec<Figure> {
        let mut figures = Vec::new();
        for work in &self.work {
            for (name, help, value) in [
                (
                    "universus_work_waiting",
                    "Work that is not done yet",
                    work.waiting,
                ),
                (
                    "universus_work_late",
                    "Work that should have been done more than a minute ago, tasks five",
                    work.late,
                ),
                (
                    "universus_work_oldest_late_seconds",
                    "Time since the oldest open work was due",
                    work.oldest_seconds,
                ),
                (
                    "universus_work_failing",
                    "Work that failed and is tried again",
                    work.failing,
                ),
                ("universus_work_dead", "Work that was given up", work.dead),
                (
                    "universus_work_dead_last_hour",
                    "Work that was given up in the last hour",
                    work.dead_last_hour,
                ),
            ] {
                figures.push(Figure {
                    name,
                    help,
                    labels: vec![("shard", shard.to_string()), ("kind", work.kind.clone())],
                    value: value as f64,
                });
            }
        }
        for (name, help, value) in [
            (
                "universus_payment_orders_paid_not_credited",
                "Orders with confirmed money and no Dark Matter",
                Some(self.orders_paid_not_credited),
            ),
            (
                "universus_payment_differences_open",
                "Differences to the payment gateways that nobody has settled",
                Some(self.payment_differences),
            ),
            (
                "universus_payment_reconciliation_age_seconds",
                "Time since the last comparison with a payment gateway ended",
                self.reconciled_seconds_ago,
            ),
            (
                "universus_payment_refunds_failed",
                "Refunds that the payment gateway did not take",
                Some(self.refunds_failed),
            ),
            (
                "universus_antiabuse_lag_seconds",
                "Time since the moment up to which the anti-cheat scan has looked",
                self.antiabuse_lag_seconds,
            ),
            (
                "universus_antiabuse_findings_open",
                "Findings of the anti-cheat scan without a verdict",
                Some(self.antiabuse_findings_open),
            ),
            (
                "universus_retention_age_seconds",
                "Time since old exports and evidence were last deleted",
                self.retention_seconds_ago,
            ),
            (
                "universus_deletion_age_seconds",
                "Time since the daily deletion of old records last ended",
                self.deletion_seconds_ago,
            ),
            (
                "universus_deletion_failures",
                "Tables that the newest daily deletion could not work off",
                Some(self.deletion_failures),
            ),
            (
                "universus_privacy_requests_overdue",
                "Privacy requests without an answer after their due date",
                Some(self.privacy_requests_overdue),
            ),
            (
                "universus_database_connections",
                "Open connections to the database, of all programs",
                Some(self.connections),
            ),
            (
                "universus_database_connections_limit",
                "Connections the server allows",
                Some(self.connections_allowed),
            ),
            (
                "universus_database_size_bytes",
                "Size of the database",
                Some(self.size_bytes),
            ),
        ] {
            if let Some(value) = value {
                figures.push(Figure {
                    name,
                    help,
                    labels: vec![("shard", shard.to_string())],
                    value: value as f64,
                });
            }
        }
        figures
    }

    /// For the admin site, with the same values.
    pub fn to_json(&self) -> Value {
        json!({
            "work": self.work.iter().map(|work| json!({
                "kind": work.kind,
                "waiting": work.waiting,
                "late": work.late,
                "oldestLateSeconds": work.oldest_seconds,
                "failing": work.failing,
                "dead": work.dead,
                "deadLastHour": work.dead_last_hour,
            })).collect::<Vec<_>>(),
            "payments": {
                "paidNotCredited": self.orders_paid_not_credited,
                "differencesOpen": self.payment_differences,
                "reconciledSecondsAgo": self.reconciled_seconds_ago,
                "refundsFailed": self.refunds_failed,
            },
            "antiabuse": {
                "lagSeconds": self.antiabuse_lag_seconds,
                "findingsOpen": self.antiabuse_findings_open,
            },
            "retentionSecondsAgo": self.retention_seconds_ago,
            "deletion": {
                "secondsAgo": self.deletion_seconds_ago,
                "failures": self.deletion_failures,
            },
            "privacyRequestsOverdue": self.privacy_requests_overdue,
            "database": {
                "connections": self.connections,
                "connectionsAllowed": self.connections_allowed,
                "sizeBytes": self.size_bytes,
            },
        })
    }
}
