//! Finding a player, and what staff see about one.

use serde_json::{json, Value};

use super::cases::universes_of;
use crate::rbac::write_player_opened;
use crate::{Database, StaffActor, StaffError, StaffScope};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerFilter {
    /// Part of the name, or the number of the account.
    pub search: Option<String>,
    /// The whole address. Only for staff who may see addresses.
    pub email: Option<String>,
    pub banned: Option<bool>,
    pub bot: Option<bool>,
    pub inactivity: Option<String>,
    pub sort: Option<String>,
    pub descending: bool,
    /// Continue after this account.
    pub after_id: Option<i32>,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerSummary {
    pub id: i32,
    pub username: String,
    pub universe_id: i64,
    pub alliance_tag: Option<String>,
    pub total_score: i64,
    pub leaderboard_rank: Option<i64>,
    pub leaderboard_hidden: bool,
    pub is_banned: bool,
    pub is_bot: bool,
    pub on_vacation: bool,
    pub inactivity: Option<String>,
    pub warnings: i64,
    pub online: bool,
    pub last_seen_at_unix: Option<i64>,
    pub registered_at_unix: Option<i64>,
    /// Lowercase UTF-8 bytes in hex for names/tags, decimal integer otherwise.
    pub sort_key: String,
}

/// Which parts of a player the staff member may see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerParts {
    /// Address, sign-ins and devices.
    pub personal: bool,
    /// Entries of the Dark Matter ledger.
    pub ledger: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerDetail {
    pub summary: PlayerSummary,
    pub dark_matter: i32,
    pub fleets_in_flight: i64,
    pub roles: Vec<String>,
    /// Stock and units of every planet and moon, as last settled.
    pub shown_badges: Value,
    pub planets: Vec<Value>,
    pub moons: Vec<Value>,
    /// Levels by name.
    pub research: Value,
    /// Orders that are waiting or under way.
    pub orders: Vec<Value>,
    pub fleets: Vec<Value>,
    /// Reports about this player.
    pub cases: Vec<Value>,
    /// Bans, warnings and cases, the newest first.
    pub bans: Vec<Value>,
    pub warnings: Vec<Value>,
    pub mutes: Vec<Value>,
    pub personal: Option<Value>,
    pub ledger: Option<Vec<Value>>,
}

const PLAYER_KEY_ID: &str = "u.id";
const PLAYER_KEY_NAME: &str = "lower(u.username) COLLATE \"C\"";
const PLAYER_KEY_UNIVERSE: &str = "u.universe_id";
const PLAYER_KEY_ALLIANCE: &str = "lower(COALESCE(a.tag, '')) COLLATE \"C\"";
const PLAYER_KEY_SCORE: &str = "COALESCE(s.total_score, 0)::BIGINT";
const PLAYER_KEY_DATE: &str = "COALESCE(u.created_at, 'epoch')";
const PLAYER_KEY_STATE: &str = "COALESCE(u.is_banned, false)::INTEGER";
const PLAYER_KEY_WARNINGS: &str = "COALESCE(w.amount, 0)";
const PLAYER_KEY_VACATION: &str = "COALESCE(u.vacation_mode, false)::INTEGER";
const PLAYER_KEY_INACTIVITY: &str = "CASE u.inactivity
    WHEN 'warning' THEN 1 WHEN 'inactive' THEN 2 WHEN 'long' THEN 3 ELSE 0 END";

const PLAYER_MATCH: &str = "WHERE u.universe_id > 0 AND u.privacy_erased_at IS NULL
              AND ($1::BIGINT[] IS NULL OR u.universe_id = ANY($1))
              AND ($2::INTEGER IS NULL OR u.id = $2)
              AND ($3::TEXT IS NULL OR u.id::TEXT = $3
                   OR strpos(lower(u.username), lower($3)) > 0)
              AND ($4::TEXT IS NULL OR lower(btrim(u.email)) = lower(btrim($4)))
              AND ($5::BOOLEAN IS NULL OR u.is_banned = $5)
              AND ($10::BOOLEAN IS NULL OR u.is_bot = $10)
              AND ($8::TEXT IS NULL OR u.inactivity = $8)";

fn player_page(sort: &str, descending: bool) -> Result<String, StaffError> {
    let player_key = match sort {
        "id" => PLAYER_KEY_ID,
        "username" => PLAYER_KEY_NAME,
        "universe" => PLAYER_KEY_UNIVERSE,
        "alliance" => PLAYER_KEY_ALLIANCE,
        "score" => PLAYER_KEY_SCORE,
        "leaderboard" if descending => "COALESCE(board.place, 0)",
        "leaderboard" => "COALESCE(board.place, 9223372036854775807)",
        "registered" => PLAYER_KEY_DATE,
        "state" => PLAYER_KEY_STATE,
        "warnings" => PLAYER_KEY_WARNINGS,
        "vacation" => PLAYER_KEY_VACATION,
        "inactivity" => PLAYER_KEY_INACTIVITY,
        _ => return Err(StaffError::Invalid("input")),
    };
    let (direction, comparison) = if descending {
        ("DESC", "<")
    } else {
        ("ASC", ">")
    };
    // Only the two allowlisted SQL fragments and direction vary. Keep candidates
    // inline so the cursor uses the same visibility filters and snapshot as the
    // page. Unreferenced unique joins drop out of the plan. Materialize at most
    // one page before computing warning counts and the inactivity policy.
    // Rank before applying staff search filters. For other sorts join the
    // board only after paging, so the cursor need not rank candidates twice.
    let board_join = "LEFT JOIN board ON board.user_id = u.id";
    let (candidate_join, page_join, place) = if sort == "leaderboard" {
        (
            board_join,
            "",
            if descending {
                "NULLIF(page.ordering, 0)"
            } else {
                "NULLIF(page.ordering, 9223372036854775807)"
            },
        )
    } else {
        ("", board_join, "board.place")
    };
    let online_seconds = super::figures::ONLINE_SECONDS;
    Ok(format!(
        "WITH policy AS (
            SELECT jsonb_object_agg(substr(parameter_key, length('auth.inactivity_') + 1), current_value) AS rules
            FROM config_parameters WHERE starts_with(parameter_key, 'auth.inactivity_')
         ), board AS (
            SELECT ranked.user_id, ROW_NUMBER() OVER (
                PARTITION BY ranked.universe_id
                ORDER BY score.total_score DESC, score.total_reached_at, score.user_id
            ) AS place
            FROM leaderboard_accounts ranked JOIN player_scores score ON score.user_id = ranked.user_id
            WHERE $1::BIGINT[] IS NULL OR ranked.universe_id = ANY($1)
         ), reviewed AS NOT MATERIALIZED (
            SELECT person.*,
                account_inactivity_at(person, (SELECT rules FROM policy), sessions.last_used,
                                      roles.user_id IS NOT NULL, paid.user_id IS NOT NULL) AS inactivity
            FROM users person
            LEFT JOIN (SELECT user_id, MAX(last_used_at) AS last_used
                       FROM auth_sessions GROUP BY user_id) sessions ON sessions.user_id = person.id
            LEFT JOIN (SELECT user_id FROM staff_role_grants
                       WHERE expires_at IS NULL OR expires_at > now()
                       GROUP BY user_id) roles ON roles.user_id = person.id
            LEFT JOIN (SELECT user_id FROM payment_orders
                       WHERE mode = 'live' AND status IN ('paid', 'chargeback_won')
                       GROUP BY user_id) paid ON paid.user_id = person.id
         ), candidates AS NOT MATERIALIZED (
            SELECT u.id, {player_key} AS ordering
            FROM reviewed u
            {candidate_join}
            LEFT JOIN alliances a ON a.id = u.alliance_id
            LEFT JOIN player_scores s ON s.user_id = u.id
            LEFT JOIN (SELECT user_id, COUNT(*) AS amount FROM user_blocks
                       WHERE block_type = 'warning' GROUP BY user_id) w ON w.user_id = u.id
            {PLAYER_MATCH}
         ), page AS MATERIALIZED (
            SELECT id, ordering FROM candidates
            WHERE $6::INTEGER IS NULL OR CASE WHEN $9::TEXT = 'id' THEN id {comparison} $6
                ELSE (ordering, id) {comparison} (SELECT ordering, id FROM candidates WHERE id = $6) END
            ORDER BY ordering {direction}, id {direction} LIMIT $7
         )
         SELECT u.id, u.username, u.universe_id, u.is_bot, u.leaderboard_hidden, a.tag AS alliance_tag,
                CASE WHEN $11::BOOLEAN THEN (SELECT COUNT(*) FROM reviewed u {PLAYER_MATCH}) END AS matched,
                {place} AS leaderboard_rank,
                COALESCE(s.total_score, 0)::BIGINT AS score,
                COALESCE(u.is_banned, false) AS is_banned,
                COALESCE(u.vacation_mode, false) AS vacation_mode,
                account_inactivity(u, (SELECT rules FROM policy)) AS inactivity,
                (SELECT COUNT(*) FROM user_blocks WHERE user_id = u.id AND block_type = 'warning') AS warnings,
                presence.online AND NOT u.is_banned AS online,
                EXTRACT(EPOCH FROM GREATEST(presence.last_seen, u.last_login))::BIGINT AS last_seen,
                EXTRACT(EPOCH FROM u.created_at)::BIGINT AS registered_at,
                CASE $9::TEXT
                    WHEN 'username' THEN encode(convert_to(page.ordering::TEXT, 'UTF8'), 'hex')
                    WHEN 'alliance' THEN encode(convert_to(page.ordering::TEXT, 'UTF8'), 'hex')
                    WHEN 'registered' THEN ((EXTRACT(EPOCH FROM COALESCE(u.created_at, 'epoch')) * 1000000)::BIGINT)::TEXT
                    ELSE page.ordering::TEXT END AS sort_key
         FROM page JOIN users u ON u.id = page.id
         {page_join}
         LEFT JOIN LATERAL (
            SELECT MAX(COALESCE(last_interaction_at, created_at)) AS last_seen,
                   COALESCE(BOOL_OR(revoked_at IS NULL AND expires_at > now()
                       AND auth_epoch_at_issue = u.auth_epoch AND universe_id = u.universe_id
                       AND COALESCE(last_interaction_at, created_at) > now() - make_interval(secs => {online_seconds})
                       AND valid_season_session(u, season_owner_id, season_owner_epoch)), FALSE) AS online
            FROM auth_sessions WHERE user_id = u.id
         ) presence ON TRUE
         LEFT JOIN alliances a ON a.id = u.alliance_id
         LEFT JOIN player_scores s ON s.user_id = u.id
         ORDER BY page.ordering {direction}, page.id {direction}"
    ))
}

/// Account membership may change between the scope check and this lock.
/// Recheck the authorized universe in the same statement as the update.
pub(super) async fn set_leaderboard_visibility(
    work: &super::Work<'_>,
    user_id: i32,
    universe_id: i64,
    hidden: bool,
) -> Result<super::Done, StaffError> {
    let before: bool = work
        .transaction
        .query_opt(
            "SELECT leaderboard_hidden FROM users WHERE id=$1 AND universe_id=$2
         AND universe_id>0 AND deleted_at IS NULL AND privacy_erased_at IS NULL
         FOR NO KEY UPDATE",
            &[&user_id, &universe_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?
        .get(0);
    if before == hidden {
        return Err(StaffError::Conflict("no_change"));
    }
    work.transaction
        .execute(
            "UPDATE users SET leaderboard_hidden=$3 WHERE id=$1 AND universe_id=$2",
            &[&user_id, &universe_id, &hidden],
        )
        .await?;
    Ok(super::Done::new(
        json!({"leaderboardHidden":before}),
        json!({"leaderboardHidden":hidden}),
    ))
}

fn summary(row: &tokio_postgres::Row) -> PlayerSummary {
    PlayerSummary {
        id: row.get("id"),
        username: row.get("username"),
        universe_id: row.get("universe_id"),
        alliance_tag: row.get("alliance_tag"),
        total_score: row.get("score"),
        leaderboard_rank: row.get("leaderboard_rank"),
        leaderboard_hidden: row.get("leaderboard_hidden"),
        is_banned: row.get("is_banned"),
        is_bot: row.get("is_bot"),
        on_vacation: row.get("vacation_mode"),
        inactivity: row.get("inactivity"),
        warnings: row.get("warnings"),
        online: row.get("online"),
        last_seen_at_unix: row.get("last_seen"),
        registered_at_unix: row.get("registered_at"),
        sort_key: row.get("sort_key"),
    }
}

impl Database {
    pub async fn search_players(
        &self,
        scope: &StaffScope,
        filter: &PlayerFilter,
    ) -> Result<Vec<PlayerSummary>, StaffError> {
        Ok(self.search_players_page(scope, filter, false).await?.0)
    }

    /// The first page may include a filtered total. Cursor reads skip the count.
    pub async fn search_players_page(
        &self,
        scope: &StaffScope,
        filter: &PlayerFilter,
        count: bool,
    ) -> Result<(Vec<PlayerSummary>, Option<i64>), StaffError> {
        let count = count && filter.after_id.is_none();
        let given = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        // A pasted #ID is exact. Plain digits still find names containing those digits.
        let mut term = given(&filter.search);
        let exact = term
            .as_deref()
            .and_then(|s| s.strip_prefix('#'))
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<i32>().ok());
        if exact.is_some() {
            term = None;
        } else if let Some(name) = term
            .as_deref()
            .and_then(|s| s.strip_prefix('@'))
            .filter(|s| !s.is_empty())
        {
            term = Some(name.to_string());
        }
        let sort = filter.sort.as_deref().unwrap_or("id");
        let sql = player_page(sort, filter.descending)?;
        let client = self.pool.get().await?;
        let rows = client
            .query(
                &sql,
                &[
                    &universes_of(scope),
                    &exact,
                    &term,
                    &given(&filter.email),
                    &filter.banned,
                    &filter.after_id,
                    &filter.limit.clamp(1, 200),
                    &filter.inactivity,
                    &sort,
                    &filter.bot,
                    &count,
                ],
            )
            .await?;
        let total = count.then(|| rows.first().map_or(0, |row| row.get("matched")));
        Ok((rows.iter().map(summary).collect(), total))
    }

    pub async fn player_universe(&self, user_id: i32) -> Result<i64, StaffError> {
        use crate::cached::Cached;
        self.pool
            .get()
            .await?
            .query_opt(
                "SELECT universe_id FROM users
                 WHERE id = $1 AND universe_id > 0 AND privacy_erased_at IS NULL",
                &[&user_id],
            )
            .await?
            .map(|row| row.get("universe_id"))
            .ok_or(StaffError::NotFound)
    }

    /// Everything about one player that the staff member may see. That it was
    /// opened, and by whom, is recorded before anything is returned (ADM-014).
    pub async fn open_player(
        &self,
        actor: &StaffActor,
        roles: &[String],
        scope: &StaffScope,
        user_id: i32,
        parts: PlayerParts,
    ) -> Result<PlayerDetail, StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let summary = transaction
            .query_opt(
                &player_page("id", false)?,
                &[
                    &universes_of(scope),
                    &Some(user_id),
                    &None::<String>,
                    &None::<String>,
                    &None::<bool>,
                    &None::<i32>,
                    &1_i64,
                    &None::<String>,
                    &"id",
                    &None::<bool>,
                    &false,
                ],
            )
            .await?
            .map(|row| summary(&row))
            .ok_or(StaffError::NotFound)?;
        // Authorization precedes every detail read. Pipeline these independent
        // lists on the same connection, preserving the audit transaction.
        use crate::cached::Cached;
        let queries = [
            "SELECT to_jsonb(planets) - ARRAY['user_id', 'visual_seed'] AS entry
             FROM planets WHERE user_id = $1 ORDER BY created_at, id",
            "SELECT (to_jsonb(moons) - 'user_id') || jsonb_build_object(
                    'robotics_factory', moon_robotics_factory, 'shipyard', moon_shipyard,
                    'nanite_factory', moon_nanite_factory) AS entry
             FROM moons WHERE user_id = $1 AND destroyed_at IS NULL ORDER BY created_at, id",
            "SELECT jsonb_build_object(
                'banId', id, 'reason', reason, 'by', suspended_by, 'rule', rule_key,
                'ruleVersion', rule_version, 'evidence', evidence, 'caseId', case_id,
                'reviewAskedAtUnix', EXTRACT(EPOCH FROM review_asked_at)::BIGINT,
                'startedAtUnix', EXTRACT(EPOCH FROM suspended_at)::BIGINT,
                'endsAtUnix', EXTRACT(EPOCH FROM expires_at)::BIGINT,
                'endedAtUnix', EXTRACT(EPOCH FROM lifted_at)::BIGINT,
                'endedBy', ended_by, 'liftedBy', lifted_by, 'liftReason', lift_reason) AS entry
             FROM account_suspensions WHERE user_id = $1 ORDER BY suspended_at DESC, id DESC",
            "SELECT jsonb_build_object(
                'warningId', id, 'reason', reason, 'by', blocked_by, 'caseId', case_id,
                'atUnix', EXTRACT(EPOCH FROM start_time)::BIGINT) AS entry
             FROM user_blocks WHERE user_id = $1 AND block_type = 'warning'
             ORDER BY start_time DESC NULLS LAST, id DESC",
            "SELECT jsonb_build_object(
                'channelId', channel_id, 'reason', reason, 'by', restricted_by,
                'endsAtUnix', EXTRACT(EPOCH FROM expires_at)::BIGINT) AS entry
             FROM chat_restrictions
             WHERE user_id = $1 AND restriction_type = 'mute'
               AND (expires_at IS NULL OR expires_at > now())
             ORDER BY created_at DESC NULLS LAST, id DESC",
            "SELECT jsonb_build_object(
                'kind', orders.kind, 'orderId', orders.id, 'planetId', orders.planet_id,
                'item', orders.item, 'status', CASE WHEN orders.paused_at IS NULL THEN orders.status ELSE 'paused' END,
                'moonId', orders.moon_id, 'targetLevel', orders.level, 'isDemolition', orders.is_demolition,
                'startsAtUnix', EXTRACT(EPOCH FROM orders.start_time)::BIGINT,
                'durationSeconds', EXTRACT(EPOCH FROM orders.end_time - COALESCE(orders.paused_at,orders.start_time))::BIGINT,
                'endsAtUnix', EXTRACT(EPOCH FROM orders.end_time)::BIGINT) AS entry
             FROM (
                SELECT 'building' AS kind, queue.id, planets.id AS planet_id,
                       queue.building_type::TEXT AS item, queue.status, queue.end_time,
                       queue.moon_id, queue.level, queue.is_demolition, queue.start_time, queue.paused_at
                FROM construction_queue AS queue
                LEFT JOIN moons ON moons.id = queue.moon_id
                JOIN planets ON planets.id = COALESCE(moons.planet_id, queue.planet_id)
                WHERE planets.user_id = $1
                UNION ALL
                SELECT 'shipyard', queue.id, planets.id, queue.unit_type::TEXT, queue.status,
                       queue.end_time, queue.moon_id, NULL, FALSE, queue.start_time, queue.paused_at
                FROM shipyard_queue AS queue
                LEFT JOIN moons ON moons.id = queue.moon_id
                JOIN planets ON planets.id = COALESCE(moons.planet_id, queue.planet_id)
                WHERE planets.user_id = $1
                UNION ALL
                SELECT 'research', id, planet_id, research_type::TEXT, status, end_time,
                       NULL, NULL, FALSE, start_time, paused_at
                FROM research_queue WHERE user_id = $1
             ) AS orders
             WHERE orders.status IN ('queued', 'processing', 'waiting')
             ORDER BY orders.end_time, orders.id",
            "SELECT jsonb_build_object(
                'fleetId', id, 'missionType', mission_type, 'status', status,
                'dueAtUnix', EXTRACT(EPOCH FROM phase_due_at)::BIGINT,
                'failedAttempts', failed_attempts,
                'cargo', jsonb_build_object('metal', cargo_metal, 'crystal', cargo_crystal,
                                            'deuterium', cargo_deuterium)) AS entry
             FROM fleets
             WHERE user_id = $1 AND status IN ('outbound', 'holding', 'returning')
             ORDER BY phase_due_at, id",
            "SELECT jsonb_build_object(
                'caseId', id, 'subjectKind', subject_kind, 'status', status,
                'decision', decision,
                'openedAtUnix', EXTRACT(EPOCH FROM opened_at)::BIGINT) AS entry
             FROM moderation_cases WHERE accused_id = $1 ORDER BY opened_at DESC, id DESC",
        ];
        let params: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[&user_id];
        let [planets, moons, bans, warnings, mutes, orders, fleets, cases] = transaction
            .query_together(queries.map(|sql| (sql, params)))
            .await?
            .map(|rows| {
                rows.into_iter()
                    .map(|row| row.get::<_, Value>("entry"))
                    .collect::<Vec<_>>()
            });
        let account = transaction
            .query_one(
                "SELECT COALESCE(dark_matter, 0) AS dark_matter, email, COALESCE(email_verified,FALSE) AS email_verified, is_bot, password_change_required, season_owner_id IS NULL AS primary_account,
                        EXTRACT(EPOCH FROM last_login)::BIGINT AS last_login,
                        COALESCE((SELECT jsonb_agg(jsonb_build_object('code', b.code, 'name', b.name,
                            'description', b.description) ORDER BY m.display_slot,m.earned_at DESC,b.id)
                            FROM shown_player_badges($1) m JOIN badges b ON b.id = m.badge_id), '[]'::jsonb) AS shown_badges,
                        (SELECT COUNT(*) FROM fleets
                         WHERE user_id = $1
                           AND status IN ('outbound', 'holding', 'returning')) AS fleets,
                        ARRAY(SELECT roles.name::TEXT FROM staff_role_grants AS held
                              JOIN roles ON roles.id = held.role_id
                              WHERE held.user_id = $1
                                AND (held.expires_at IS NULL OR held.expires_at > now())
                              ORDER BY 1) AS roles
                 FROM users WHERE id = $1",
                &[&user_id],
            )
            .await?;
        let research = transaction
            .query_opt(
                "SELECT to_jsonb(research) - ARRAY['id', 'user_id'] AS levels
                 FROM research WHERE user_id = $1",
                &[&user_id],
            )
            .await?
            .map_or(Value::Null, |row| row.get("levels"));
        let personal = if parts.personal {
            // Enrollment dates only. Never return phone numbers, factor secrets,
            // credential IDs or session proofs in the verification summary.
            let verification: Value = transaction.query_one(
                "SELECT jsonb_build_object(
                    'emailAtUnix', CASE WHEN u.email_verified THEN EXTRACT(EPOCH FROM u.email_verified_at)::BIGINT END,
                    'phoneVerified', COALESCE(u.phone_verified, FALSE),
                    'phoneAtUnix', CASE WHEN u.phone_verified THEN EXTRACT(EPOCH FROM u.phone_verified_at)::BIGINT END,
                    'authenticatorAtUnix', EXTRACT(EPOCH FROM f.confirmed_at)::BIGINT,
                    'passkeys', (SELECT COUNT(*) FROM auth_passkeys p WHERE p.user_id = u.id),
                    'lastPasskeyAtUnix', (SELECT EXTRACT(EPOCH FROM MAX(p.created_at))::BIGINT FROM auth_passkeys p WHERE p.user_id = u.id)
                 ) FROM users u LEFT JOIN auth_second_factors f ON f.user_id = u.id WHERE u.id = $1",
                &[&user_id],
            ).await?.get(0);
            let sessions = transaction
                .query(
                    "SELECT jsonb_build_object(
                        'device', device_label,
                        'startedAtUnix', EXTRACT(EPOCH FROM created_at)::BIGINT,
                        'lastUsedAtUnix', EXTRACT(EPOCH FROM last_used_at)::BIGINT,
                        'open', revoked_at IS NULL AND expires_at > now()) AS entry
                     FROM auth_sessions WHERE user_id = $1
                     ORDER BY created_at DESC LIMIT 50",
                    &[&user_id],
                )
                .await?;
            Some(json!({
                "email": account.get::<_, String>("email"),
                "verification": verification,
                "passwordChangeRequired": account.get::<_, bool>("password_change_required"),
                "primaryAccount": account.get::<_, bool>("primary_account"),
                "emailVerified": account.get::<_, bool>("email_verified"),
                "isBot": account.get::<_, bool>("is_bot"),
                "lastLoginAtUnix": account.get::<_, Option<i64>>("last_login"),
                "sessions": sessions
                    .iter()
                    .map(|row| row.get::<_, Value>("entry"))
                    .collect::<Vec<_>>(),
            }))
        } else {
            None
        };
        let ledger = if parts.ledger {
            let rows = transaction
                .query(
                    "SELECT jsonb_build_object(
                        'entryId', id, 'amount', amount, 'balanceAfter', balance_after,
                        'kind', kind, 'reason', reason, 'by', staff_id,
                        'atUnix', EXTRACT(EPOCH FROM created_at)::BIGINT) AS entry
                     FROM dark_matter_ledger WHERE user_id = $1
                     ORDER BY created_at DESC, id DESC LIMIT 100",
                    &[&user_id],
                )
                .await?;
            Some(rows.iter().map(|row| row.get("entry")).collect())
        } else {
            None
        };
        write_player_opened(
            &*transaction,
            actor,
            roles,
            summary.universe_id,
            user_id,
            json!({"personal": parts.personal, "ledger": parts.ledger}),
        )
        .await?;
        transaction.commit().await?;
        Ok(PlayerDetail {
            summary,
            dark_matter: account.get("dark_matter"),
            fleets_in_flight: account.get("fleets"),
            roles: account.get("roles"),
            shown_badges: account.get("shown_badges"),
            planets,
            moons,
            bans,
            warnings,
            mutes,
            orders,
            fleets,
            cases,
            research,
            personal,
            ledger,
        })
    }
}

/// Bind the confirmation to exactly the address inspected by the operator.
/// No cleartext address or secret is included in command fingerprints.
#[derive(Clone, Debug)]
pub struct EmailConfirmation {
    expected: [u8; 32],
    key: crate::CommunicationEvidenceKey,
}

impl PartialEq for EmailConfirmation {
    fn eq(&self, other: &Self) -> bool {
        self.expected == other.expected
    }
}

impl EmailConfirmation {
    pub(super) async fn recover(
        &self,
        work: &super::Work<'_>,
        user_id: i32,
        require: Option<bool>,
    ) -> Result<super::Done, StaffError> {
        let row = work
            .transaction
            .query_opt(
                "SELECT email::TEXT, password_change_required,
                    staff_reset_last_at > now() - interval '5 minutes' AS cooling
             FROM users WHERE id=$1 AND NOT is_bot AND deleted_at IS NULL
               AND account_status IS DISTINCT FROM 'deleted' AND privacy_erased_at IS NULL
               AND NOT privacy_erasure_pending AND NOT privacy_restriction_active
               AND season_owner_id IS NULL AND email_verified AND btrim(email) <> ''
             FOR UPDATE",
                &[&user_id],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        let email: String = row.get("email");
        if self.key.evidence_hmac("admin.verify_email", &email) != self.expected {
            return Err(StaffError::Conflict("changed_meanwhile"));
        }
        let was: bool = row.get("password_change_required");
        let send = require != Some(false);
        if send && row.get::<_, Option<bool>>("cooling").unwrap_or(false) {
            return Err(StaffError::Conflict("reset_recently_requested"));
        }
        let required = require.unwrap_or(was);
        work.transaction
            .execute(
                "UPDATE users SET password_change_required=$2,
              staff_reset_pending_at=CASE WHEN $3 THEN now() ELSE staff_reset_pending_at END,
              staff_reset_last_at=CASE WHEN $3 THEN now() ELSE staff_reset_last_at END
             WHERE id=$1",
                &[&user_id, &required, &send],
            )
            .await?;
        Ok(super::Done::new(
            json!({"changeOnLogin":was}),
            json!({"resetQueued":send,"changeOnLogin":required}),
        ))
    }

    pub fn new(email: &str, key: &crate::CommunicationEvidenceKey) -> Self {
        Self {
            expected: key.evidence_hmac("admin.verify_email", email),
            key: key.clone(),
        }
    }

    pub(super) async fn apply(
        &self,
        work: &super::Work<'_>,
        user_id: i32,
    ) -> Result<super::Done, StaffError> {
        let row = work.transaction.query_opt(
            "SELECT universe_id, email::TEXT, COALESCE(email_verified,FALSE) AS verified
             FROM users WHERE id = $1 AND NOT is_bot AND deleted_at IS NULL
               AND account_status IS DISTINCT FROM 'deleted' AND privacy_erased_at IS NULL
               AND NOT privacy_erasure_pending AND NOT privacy_restriction_active AND btrim(email) <> ''
             FOR UPDATE", &[&user_id]
        ).await?.ok_or(StaffError::NotFound)?;
        let email: String = row.get("email");
        if row.get::<_, bool>("verified")
            || self.key.evidence_hmac("admin.verify_email", &email) != self.expected
        {
            return Err(StaffError::Conflict("changed_meanwhile"));
        }
        crate::auth::mark_address_verified(
            work.transaction,
            row.get("universe_id"),
            user_id,
            &email,
            &self.key,
            "admin_override",
        )
        .await
        .map_err(|error| match error {
            crate::AuthSessionError::Database(cause) => StaffError::Database(cause),
            _ => StaffError::Invalid("input"),
        })?;
        Ok(super::Done::new(
            json!({"emailVerified":false}),
            json!({"emailVerified":true}),
        ))
    }
}
