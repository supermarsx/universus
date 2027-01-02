//! Computer players: whose turn it is, what they may see, what they did, and
//! the limits between bots and people (BOT-001 to BOT-010).
//!
//! A bot plays through the functions that people use. This module gives no
//! orders. It hands a bot to one worker at a time, and writes down what the bot
//! is about to do before it does it, so that a turn cut short is looked up and
//! never done twice.

use std::collections::BTreeMap;

use adapter_provider_bot::{Capabilities, Personality, Profile, Schedule};
use deadpool_postgres::Object;
use game_fleet::FleetMissionType;
use serde_json::Value;
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use crate::fleet::config::load_fleet_server_config;
use crate::fleet::launch::planet_limit;
use crate::fleet::types::map_fleet_db_error;
use crate::{
    Database, DbResult, FleetWriteError, MarketError, PrivacyError, PrivacyRequestCreateInput,
    PrivacyRequestType,
};

/// Ends the name of every bot. No name of a person can contain a space.
pub const BOT_MARK: &str = " [BOT]";

/// A turn that a worker left open is judged after this time. A turn takes at
/// most half of it.
pub const BOT_TURN_SECONDS: i64 = 12;
const JUDGE_AFTER_SECONDS: i64 = 60;

const DAY_SECONDS: i64 = 24 * 60 * 60;
/// How long a refused order waits before the same bot tries it again.
const AVOID_MINUTES: i32 = 60;
/// A target that refused a fleet, mostly because of protection, is left alone
/// for longer.
const AVOID_TARGET_MINUTES: i32 = 12 * 60;
const TURNS_KEPT_DAYS: i32 = 7;
const REMOVAL_CHECK_SECONDS: i64 = 5 * 60;

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

// --- Limits -----------------------------------------------------------------

async fn whole_setting(
    transaction: &Transaction<'_>,
    attacker: i32,
    key: &str,
) -> Result<i64, FleetWriteError> {
    let row = transaction
        .query_opt(
            "SELECT COALESCE(world.game_settings ->> setting.parameter_key, setting.current_value)
             FROM users AS player
             JOIN universes AS world ON world.id = player.universe_id
             JOIN config_parameters AS setting ON setting.parameter_key = $1
             WHERE player.id = $2 AND setting.retired_at IS NULL",
            &[&key, &attacker],
        )
        .await
        .map_err(map_fleet_db_error)?;
    row.and_then(|row| row.get::<_, Option<String>>(0))
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| (0.0..=1e9).contains(value))
        .map(|value| value as i64)
        .ok_or_else(|| FleetWriteError::Database(format!("the setting {key} is unusable")))
}

/// Limits between bots and people, for fleets that attack or spy (BOT-007).
/// Launches count, also recalled ones, and a salvo of missiles counts as an
/// attack. Two people fight without any of this.
///
/// The caller holds the locks on both players, so launches at the same moment
/// see each other.
pub(crate) async fn ensure_bot_limits(
    transaction: &Transaction<'_>,
    attacker: i32,
    target_owner: i32,
    mission_type: FleetMissionType,
) -> Result<(), FleetWriteError> {
    let missions: &[&str] = match mission_type {
        FleetMissionType::Espionage => &["espionage"],
        FleetMissionType::Attack
        | FleetMissionType::AcsAttack
        | FleetMissionType::AcsJoin
        | FleetMissionType::Destroy => &["attack", "acs_attack", "acs_join", "destroy"],
        _ => return Ok(()),
    };
    let sides = transaction
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM users WHERE id = $1 AND is_bot) AS from_bot,
                    EXISTS (SELECT 1 FROM users WHERE id = $2 AND is_bot) AS to_bot",
            &[&attacker, &target_owner],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let (from_bot, to_bot) = (sides.get::<_, bool>(0), sides.get::<_, bool>(1));
    // Seconds until fewer than `limit` of the launches that match lie in the
    // last day.
    let wait = |limit: i64, matching: &'static str| async move {
        transaction
            .query_opt(
                &format!(
                    "SELECT GREATEST(1, seconds_left(departed_at, $3::BIGINT)) AS wait
                     FROM (
                         SELECT user_id, target_owner_id, departed_at, id::BIGINT AS id
                         FROM fleets WHERE mission_type = ANY ($4)
                         UNION ALL
                         SELECT attacker_id, defender_id, launched_at, id::BIGINT
                         FROM missile_attacks WHERE 'attack' = ANY ($4)
                     ) AS launches
                     WHERE departed_at > clock_timestamp() - $3::BIGINT * INTERVAL '1 second'
                       AND $1::INTEGER IS NOT NULL AND $2::INTEGER IS NOT NULL
                       AND ({matching})::BOOLEAN
                     ORDER BY departed_at DESC, id DESC
                     OFFSET $5 LIMIT 1"
                ),
                &[
                    &attacker,
                    &target_owner,
                    &DAY_SECONDS,
                    &missions,
                    &(limit - 1),
                ],
            )
            .await
            .map(|row| row.map(|row| row.get::<_, i64>("wait")))
            .map_err(map_fleet_db_error)
    };
    let mut longest = None;
    if from_bot {
        longest = wait(1, "user_id = $1 AND target_owner_id = $2").await?;
        if !to_bot {
            let limit =
                whole_setting(transaction, attacker, "bots.attacks_on_one_player_per_day").await?;
            if limit == 0 {
                return Err(FleetWriteError::TargetProtected);
            }
            longest = longest.max(
                wait(
                    limit,
                    "target_owner_id = $2
                     AND EXISTS (SELECT 1 FROM users WHERE id = launches.user_id AND is_bot)",
                )
                .await?,
            );
        }
    } else if to_bot && mission_type != FleetMissionType::Espionage {
        for (key, matching) in [
            (
                "bots.raids_per_bot_per_day",
                "user_id = $1 AND target_owner_id = $2",
            ),
            (
                "bots.raids_by_player_per_day",
                "user_id = $1
                 AND EXISTS (SELECT 1 FROM users WHERE id = target_owner_id AND is_bot)",
            ),
        ] {
            let limit = whole_setting(transaction, attacker, key).await?;
            if limit > 0 {
                longest = longest.max(wait(limit, matching).await?);
            }
        }
    }
    match longest {
        Some(retry_after_seconds) => Err(FleetWriteError::RateLimited {
            retry_after_seconds,
        }),
        None => Ok(()),
    }
}

// --- Turns --------------------------------------------------------------------

/// A bot in the hands of this worker. While it lives no other worker gets the
/// same bot. If it is dropped before [`Self::finish`], its connection closes
/// and the bot is free again.
pub struct BotTurn {
    lock: Option<Object>,
    pub user_id: i32,
    pub universe_id: i64,
    pub profile: Profile,
    pub capabilities: Capabilities,
    pub schedule: Schedule,
    /// Number of this turn.
    pub turn: i64,
    /// On its way out: it only cleans up.
    pub removing: bool,
    /// An incoming flight has been visible for long enough to react.
    pub alert: bool,
    second_of_day: i64,
}

impl Drop for BotTurn {
    fn drop(&mut self) {
        // Its transaction is still open, so the connection cannot go back.
        if let Some(connection) = self.lock.take() {
            drop(Object::take(connection));
        }
    }
}

impl BotTurn {
    /// Whether the bot sleeps now by its schedule.
    pub fn is_asleep(&self) -> bool {
        !self.schedule.is_active(self.second_of_day)
    }

    /// Repeats of this turn carry the same id, so the game acts once.
    pub fn command_id(&self) -> String {
        format!("bot-{}-{}", self.user_id, self.turn)
    }

    /// Ends the turn and says when the next one is. `fault` is an error of the
    /// server, which makes the bot wait longer each time.
    pub async fn finish(mut self, fault: Option<&str>) -> DbResult<()> {
        let pause = if self.removing {
            REMOVAL_CHECK_SECONDS
        } else {
            self.schedule
                .seconds_to_next_turn(self.second_of_day, self.profile.seed, self.turn)
        };
        let connection = self.lock.as_ref().ok_or("the turn is over already")?;
        connection
            .execute(
                "UPDATE bots
                 SET turns = $2, last_turn_at = now(),
                     failures = CASE WHEN $4::TEXT IS NULL THEN 0 ELSE failures + 1 END,
                     last_error = LEFT($4, 500),
                     next_turn_at = CASE WHEN $5 AND next_turn_at > now() AND $4::TEXT IS NULL
                         THEN next_turn_at
                         ELSE clock_timestamp() + INTERVAL '1 second' * CASE
                         WHEN $4::TEXT IS NULL THEN $3::BIGINT
                         ELSE GREATEST($3, LEAST(60 * (1::BIGINT << LEAST(failures, 6)), 3600))
                     END END
                 WHERE user_id = $1",
                &[&self.user_id, &self.turn, &pause, &fault, &self.alert],
            )
            .await
            .map_err(text)?;
        connection.batch_execute("COMMIT").await.map_err(text)?;
        // Only now can the connection be used again.
        self.lock = None;
        Ok(())
    }
}

/// What a bot is about to do.
#[derive(Debug, Clone, PartialEq)]
pub struct BotPlan {
    pub kind: &'static str,
    pub key: String,
    pub action: Value,
    pub why: &'static str,
}

/// Where the newest order before a planned one is looked up.
fn queue_of(kind: &str) -> Option<&'static str> {
    match kind {
        "build" => Some("construction_queue"),
        "research" => Some("research_queue"),
        "produce" => Some("shipyard_queue"),
        _ => None,
    }
}

// Pause-all is an emergency stop, even in a universe explicitly set to true.
// A scoped false is independent of the operational pause/resume switch.
pub(crate) const MAY_PLAY: &str = "EXISTS (
        SELECT 1 FROM config_parameters
        WHERE parameter_key = 'bots.enabled' AND current_value = 'true'
    ) AND COALESCE(universe.game_settings ->> 'bots.enabled', 'true') = 'true'
      AND NOT universe.bots_paused AND universe.state = 'online'
      AND (universe.launch_at IS NULL OR universe.launch_at <= statement_timestamp())
      AND universe_next_open_at(universe.play_hours,statement_timestamp()) IS NULL";

// Only public warnings at a bot's own planet, never probes, attacks
// on a moon or the attacker's strength. Vary response latency by fleet and
// account (35..109 seconds). A completed wake consumes the whole wave.
// Checking the recorded plan also covers a worker lost before finish().
const VISIBLE_ATTACKS: &str = "
          FROM fleets f
          JOIN bots b ON b.user_id = f.target_owner_id
          JOIN planets p ON p.id = f.target_planet_id AND p.user_id = b.user_id
                        AND p.universe_id = f.universe_id
         CROSS JOIN LATERAL (
             SELECT f.departed_at + (35 + abs(hashint4(f.id # b.user_id)::bigint) % 75)
                      * interval '1 second' AS ready_at
         ) reaction
         WHERE b.state='active' AND b.failures=0
           AND COALESCE(b.capabilities->'defend','true'::jsonb)='true'::jsonb
           AND f.status='outbound' AND f.target_kind='planet'
           AND f.mission_type IN ('attack','acs_attack','acs_join')
           AND f.arrives_at > now() AND b.user_id <> f.user_id
           AND (b.last_turn_at IS NULL OR b.last_turn_at < reaction.ready_at)
           AND b.user_id IN (SELECT hostile_fleet_watchers(f.id))
           AND NOT EXISTS (SELECT 1 FROM bot_turns t WHERE t.user_id=b.user_id
                           AND t.created_at >= f.departed_at AND t.state <> 'lost')";

fn incoming() -> &'static str {
    static JOIN: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        format!(
            "LEFT JOIN (SELECT b.user_id, min(f.arrives_at) AS impact {VISIBLE_ATTACKS}
                    AND reaction.ready_at <= now() GROUP BY b.user_id
         ) warning ON warning.user_id=bot.user_id"
        )
    });
    &JOIN
}

impl Database {
    /// Earliest regular turn, eligible defensive reaction or recovery of an
    /// interrupted turn. The claim transaction still checks all permissions.
    pub async fn bot_deadline(&self) -> DbResult<Option<std::time::Duration>> {
        static SQL: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            format!(
            "SELECT (EXTRACT(EPOCH FROM (LEAST(
               (SELECT bot.next_turn_at FROM bots bot
                 JOIN users account ON account.id = bot.user_id
                 JOIN universes universe ON universe.id = account.universe_id
                WHERE bot.state IN ('active', 'removing')
                  AND (bot.state = 'removing' OR ({MAY_PLAY}))
                  AND NOT EXISTS (SELECT 1 FROM bot_turns t WHERE t.user_id=bot.user_id
                       AND t.state='planned' AND t.created_at > now()-$1::bigint*interval '1 second')
                ORDER BY bot.next_turn_at, bot.user_id LIMIT 1),
               (SELECT min(reaction.ready_at) FROM (
                    SELECT f.universe_id, reaction.ready_at {VISIBLE_ATTACKS}
                     AND reaction.ready_at < f.arrives_at
                ) reaction JOIN universes universe ON universe.id=reaction.universe_id
                WHERE {MAY_PLAY}),
               (SELECT min(t.created_at) + $1::bigint*interval '1 second'
                  FROM bot_turns t WHERE t.state='planned'
                   AND t.created_at > now()-$1::bigint*interval '1 second')
             ) - clock_timestamp())) * 1000000)::bigint"
        )
        });
        let client = self.pool.get().await.map_err(text)?;
        let row = client
            .query_one(SQL.as_str(), &[&JUDGE_AFTER_SECONDS])
            .await
            .map_err(text)?;
        Ok(row
            .get::<_, Option<i64>>(0)
            .map(|micros| std::time::Duration::from_micros(micros.max(0) as u64)))
    }

    /// The bot that has waited longest for its turn, or `None` if no turn is
    /// due. A bot that another worker holds is passed over.
    pub async fn claim_bot_turn(&self) -> DbResult<Option<BotTurn>> {
        let connection = self.pool.get().await.map_err(text)?;
        connection.batch_execute("BEGIN").await.map_err(text)?;
        // From here on every early return closes the connection.
        let mut held = BotTurn {
            lock: Some(connection),
            user_id: 0,
            universe_id: 0,
            capabilities: Capabilities::default(),
            profile: Profile {
                personality: Personality::Balanced,
                difficulty: 1,
                seed: 0,
            },
            schedule: Schedule {
                active_from_hour: 0,
                active_hours: 24,
                actions_per_hour: 1,
            },
            turn: 0,
            removing: false,
            alert: false,
            second_of_day: 0,
        };
        let connection = held.lock.as_ref().ok_or("no connection")?;
        let row = connection
            .query_opt(
                &format!(
                    "SELECT bot.user_id, account.universe_id, bot.personality,
                            bot.difficulty, bot.seed, bot.active_from_hour, bot.active_hours,
                            bot.actions_per_hour, bot.turns, bot.state, bot.capabilities,
                            warning.impact IS NOT NULL AS alert,
                            FLOOR(EXTRACT(EPOCH FROM
                                (now() AT TIME ZONE 'UTC')::TIME))::BIGINT AS second_of_day
                     FROM bots AS bot
                     JOIN users AS account ON account.id = bot.user_id
                     JOIN universes AS universe ON universe.id = account.universe_id
                     {incoming}
                     WHERE (bot.next_turn_at <= now() OR warning.impact IS NOT NULL)
                       AND (bot.state = 'removing' OR (bot.state = 'active' AND {MAY_PLAY}))
                       AND NOT EXISTS (
                           SELECT 1 FROM bot_turns AS open
                           WHERE open.user_id = bot.user_id AND open.state = 'planned'
                             AND open.created_at > now() - $1::BIGINT * INTERVAL '1 second')
                     ORDER BY warning.impact NULLS LAST, bot.next_turn_at, bot.user_id
                     LIMIT 1
                     FOR NO KEY UPDATE OF bot SKIP LOCKED",
                    incoming = incoming()
                ),
                &[&JUDGE_AFTER_SECONDS],
            )
            .await
            .map_err(text)?;
        let Some(row) = row else {
            connection.batch_execute("ROLLBACK").await.map_err(text)?;
            held.lock = None;
            return Ok(None);
        };
        let user_id: i32 = row.get("user_id");
        settle_open_turn(connection, user_id).await?;
        // A turn that was cut short has used its number.
        let last: i64 = connection
            .query_one(
                "SELECT GREATEST($2, COALESCE(MAX(turn), 0)) FROM bot_turns WHERE user_id = $1",
                &[&user_id, &row.get::<_, i64>("turns")],
            )
            .await
            .map_err(text)?
            .get(0);
        let personality: String = row.get("personality");
        let small = |name: &str| row.get::<_, i16>(name).unsigned_abs();
        held.capabilities = row.get::<_, Json<Capabilities>>("capabilities").0;
        held.profile = Profile {
            personality: Personality::parse(&personality)
                .ok_or_else(|| format!("unknown personality {personality}"))?,
            difficulty: small("difficulty") as u8,
            seed: row.get("seed"),
        };
        held.alert = row.get("alert");
        held.schedule = Schedule {
            active_from_hour: small("active_from_hour") as u8,
            active_hours: small("active_hours") as u8,
            actions_per_hour: small("actions_per_hour"),
        };
        held.user_id = user_id;
        held.universe_id = row.get("universe_id");
        held.turn = last + 1;
        held.removing = row.get::<_, &str>("state") == "removing";
        held.second_of_day = row.get("second_of_day");
        Ok(Some(held))
    }

    /// Writes down what the bot is about to do. `false` if the bots, those of
    /// its universe or itself were paused since the turn began: then the bot
    /// must not act (BOT-003).
    pub async fn plan_bot_turn(&self, turn: &BotTurn, plan: &BotPlan) -> DbResult<bool> {
        let before = queue_of(plan.kind).map_or_else(
            || "0::BIGINT".to_string(),
            |queue| format!("(SELECT COALESCE(MAX(id), 0)::BIGINT FROM {queue})"),
        );
        let client = self.pool.get().await.map_err(text)?;
        client
            .execute(
                &format!(
                    "INSERT INTO bot_turns
                        (user_id, turn, kind, action_key, action, why, before_id)
                     SELECT bot.user_id, $2, $3, $4, $5, $6, {before}
                     FROM bots AS bot
                     JOIN users AS account ON account.id = bot.user_id
                     JOIN universes AS universe ON universe.id = account.universe_id
                     WHERE bot.user_id = $1 AND bot.state = 'active' AND {MAY_PLAY}
                       AND $7::JSONB @> bot.capabilities"
                ),
                &[
                    &turn.user_id,
                    &turn.turn,
                    &plan.kind,
                    &plan.key,
                    &Json(&plan.action),
                    &plan.why,
                    &Json(&turn.capabilities),
                ],
            )
            .await
            .map(|rows| rows == 1)
            .map_err(text)
    }

    /// Closes a planned turn. `refusal` is why the game did not accept the order.
    pub async fn close_bot_turn(&self, turn: &BotTurn, refusal: Option<&str>) -> DbResult<()> {
        let client = self.pool.get().await.map_err(text)?;
        client
            .execute(
                "UPDATE bot_turns
                 SET state = CASE WHEN $3::TEXT IS NULL THEN 'done' ELSE 'refused' END,
                     detail = LEFT($3, 500), finished_at = clock_timestamp()
                 WHERE user_id = $1 AND turn = $2 AND state = 'planned'",
                &[&turn.user_id, &turn.turn, &refusal],
            )
            .await
            .map(|_| ())
            .map_err(text)
    }

    /// Bots whose turn has come and may be played now.
    pub async fn due_bots(&self) -> DbResult<i64> {
        let client = self.pool.get().await.map_err(text)?;
        client
            .query_one(
                &format!(
                    "SELECT COUNT(*) FROM bots AS bot
                     JOIN users AS account ON account.id = bot.user_id
                     JOIN universes AS universe ON universe.id = account.universe_id
                     {incoming}
                     WHERE (bot.next_turn_at <= now() OR warning.impact IS NOT NULL)
                       AND (bot.state = 'removing' OR (bot.state = 'active' AND {MAY_PLAY}))",
                    incoming = incoming()
                ),
                &[],
            )
            .await
            .map(|row| row.get(0))
            .map_err(text)
    }

    /// Forgets turns that nobody will look at again.
    pub async fn delete_old_bot_turns(&self) -> DbResult<u64> {
        let client = self.pool.get().await.map_err(text)?;
        client
            .execute(
                "DELETE FROM bot_turns
                 WHERE state <> 'planned' AND created_at < now() - make_interval(days => $1)",
                &[&TURNS_KEPT_DAYS],
            )
            .await
            .map_err(text)
    }
}

/// Judges a turn whose worker is gone: was the order given or not? It is not
/// given again. The bot looks at the world anew and decides anew.
async fn settle_open_turn(connection: &Object, user_id: i32) -> DbResult<()> {
    let open = connection
        .query(
            // The previous recovery can roll back while a later order commits
            // on its own connection. Never credit that order to both turns.
            "SELECT t.turn, t.kind, t.action, t.before_id,
                    (SELECT later.before_id FROM bot_turns AS later
                     WHERE later.user_id = t.user_id AND later.kind = t.kind
                       AND later.turn > t.turn ORDER BY later.turn LIMIT 1) AS through_id
             FROM bot_turns AS t WHERE t.user_id = $1 AND t.state = 'planned'",
            &[&user_id],
        )
        .await
        .map_err(text)?;
    for row in open {
        let turn: i64 = row.get("turn");
        let kind: String = row.get("kind");
        let action: Value = row.get("action");
        let before: i64 = row.get("before_id");
        let through = row.get::<_, Option<i64>>("through_id").unwrap_or(i64::MAX);
        let command = format!("bot-{user_id}-{turn}");
        let item = |name: &str| action[name].as_str().unwrap_or_default().to_string();
        let found = if kind.starts_with("alliance_") {
            crate::bot_society::recover(connection, user_id, &kind, &action).await?
        } else {
            match kind.as_str() {
            "matrix_visit" => connection.query_opt(
                "SELECT 1 FROM matrix_progress WHERE user_id=$1 AND source='visit' AND last_day=$2::TEXT::date",
                &[&user_id, &item("day")],
            ).await,
            "matrix_claim" => connection.query_opt(
                "SELECT 1 FROM matrix_claims WHERE user_id=$1 AND level=$2::BIGINT AND answer->'reward'->>'code'=$3",
                &[&user_id, &action["level"].as_i64(), &item("code")],
            ).await,
            "daily" => connection.query_opt(
                "SELECT 1 FROM dark_matter_ledger WHERE user_id=$1
                   AND kind='daily_check_in' AND reference=$2",
                &[&user_id, &item("day")],
            ).await,
            "badge_claim" => connection.query_opt(
                "SELECT 1 FROM user_badges WHERE user_id=$1 AND badge_id=$2::BIGINT",
                &[&user_id, &action["badgeId"].as_i64()],
            ).await,
            "badge_display" => connection.query_opt(
                "SELECT 1 WHERE (SELECT COALESCE(jsonb_agg(badge_id ORDER BY display_slot),'[]')
                   FROM user_badges WHERE user_id=$1 AND display_slot IS NOT NULL) = $2::JSONB",
                &[&user_id, &action["badgeIds"]],
            ).await,
            "avatar_equip" => connection.query_opt(
                "SELECT 1 FROM player_cosmetics WHERE user_id=$1 AND cosmetic_code=$2
                   AND kind='avatar' AND worn",
                &[&user_id, &item("code")],
            ).await,
            "build" => {
                connection
                    .query_opt(
                        "SELECT 1 FROM construction_queue AS entry
                         JOIN planets ON planets.id = entry.planet_id
                         WHERE planets.user_id = $1 AND entry.id > $2::BIGINT AND entry.id <= $4::BIGINT
                           AND building_type = $3
                         LIMIT 1",
                        &[&user_id, &before, &item("building"), &through],
                    )
                    .await
            }
            "research" => {
                connection
                    .query_opt(
                        "SELECT 1 FROM research_queue
                         WHERE user_id = $1 AND id > $2::BIGINT AND id <= $4::BIGINT
                           AND research_type = $3 LIMIT 1",
                        &[&user_id, &before, &item("research"), &through],
                    )
                    .await
            }
            "produce" => {
                connection
                    .query_opt(
                        "SELECT 1 FROM shipyard_queue AS entry
                         JOIN planets ON planets.id = entry.planet_id
                         WHERE planets.user_id = $1 AND entry.id > $2::BIGINT AND entry.id <= $4::BIGINT
                           AND unit_type = $3
                         LIMIT 1",
                        &[&user_id, &before, &item("unit"), &through],
                    )
                    .await
            }
            _ => {
                connection
                    .query_opt(
                        "SELECT 1 FROM fleets WHERE user_id = $1 AND command_id = $2
                         UNION ALL
                         SELECT 1 FROM premium_purchases WHERE user_id = $1 AND command_id = $2 || '-shop'
                         UNION ALL
                         SELECT 1 FROM market_listings
                         WHERE (seller_id = $1 AND command_id = $2)
                            OR (seller_id = $1 AND reprice_command_id = $2)
                            OR (buyer_id = $1 AND buyer_command_id = $2)
                         LIMIT 1",
                        &[&user_id, &command],
                    )
                    .await
            }
        }
        .map_err(text)?
        .is_some()
        };
        connection
            .execute(
                "UPDATE bot_turns
                 SET state = $3, detail = 'the worker stopped', finished_at = clock_timestamp()
                 WHERE user_id = $1 AND turn = $2",
                &[&user_id, &turn, &if found { "done" } else { "lost" }],
            )
            .await
            .map_err(text)?;
    }
    Ok(())
}

// --- What a bot can see ---------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotTargetRow {
    pub report_id: Option<i32>,
    pub planet_id: i32,
    pub place: (i32, i32, i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFleetRow {
    pub mission: String,
    pub target: (i32, i32, i32),
    pub ships: BTreeMap<String, i64>,
}

/// What a person in the place of the bot reads off the map, the rankings and
/// its own fleet pages, apart from planets, queues and reports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotSurroundings {
    /// Full-speed marketplace flights are unavailable during a merge.
    pub trade_movement: Option<game_fleet::MovementSettings>,
    pub on_vacation: bool,
    /// Banned, locked or restricted: the account cannot act.
    pub restricted: bool,
    /// Own fleets in flight.
    pub fleets: Vec<BotFleetRow>,
    pub free_fleet_slots: i64,
    pub free_expedition_slots: i64,
    pub free_colony_slots: i64,
    /// Seconds until the next hostile fleet arrives, by the planet it flies to.
    pub attacks: Vec<(i32, i64)>,
    /// Nearest first.
    pub targets: Vec<BotTargetRow>,
    pub debris: Vec<((i32, i32, i32), i64)>,
    pub empty_places: Vec<(i32, i32, i32)>,
    pub expedition_position: i32,
    pub avoid: Vec<String>,
}

impl Database {
    /// `raids` is whether targets are wanted. `reach` is how many systems away
    /// the bot looks.
    pub async fn bot_surroundings(
        &self,
        user_id: i32,
        universe_id: i64,
        raids: bool,
        reach: i32,
    ) -> DbResult<BotSurroundings> {
        let mut client = self.pool.get().await.map_err(text)?;
        let transaction = client.transaction().await.map_err(text)?;
        // While a merge is announced nothing takes off, but bots build on.
        let config = load_fleet_server_config(&transaction, universe_id).await;
        let (trade_movement, rules) = match config {
            Ok(config) => (Some(config.movement(100, 0)), config.rules),
            Err(FleetWriteError::UniverseMerging(_)) => {
                let settings =
                    crate::config::load_balance_for(&*transaction, Some(universe_id)).await;
                (None, settings.map_err(text)?.fleet)
            }
            Err(error) => return Err(text(error)),
        };
        let own = transaction
            .query_one(
                "SELECT account.vacation_mode,
                        account.is_banned OR account.privacy_restriction_active
                            OR account.privacy_erasure_pending
                            OR COALESCE(account.is_locked, FALSE)
                            OR COALESCE(account.account_status, 'active') <> 'active'
                            AS restricted,
                        COALESCE(research.computer_technology, 0) AS computer,
                        COALESCE(research.astrophysics, 0) AS astrophysics,
                        COALESCE(score.total_score, 0)::BIGINT AS score,
                        home.id AS home, home.galaxy, home.system,
                        (SELECT COUNT(*) FROM planets WHERE user_id = $1) AS planets,
                        flying.total, flying.expeditions, flying.colonists, flying.from_home
                 FROM users AS account
                 LEFT JOIN research ON research.user_id = account.id
                 LEFT JOIN player_scores AS score ON score.user_id = account.id
                 LEFT JOIN LATERAL (
                     SELECT id, galaxy, system FROM planets WHERE user_id = $1
                     ORDER BY created_at, id LIMIT 1
                 ) AS home ON TRUE
                 CROSS JOIN LATERAL (
                     SELECT COUNT(*) AS total,
                            COUNT(*) FILTER (WHERE mission_type = 'expedition') AS expeditions,
                            COUNT(*) FILTER (WHERE mission_type = 'colonize'
                                               AND status = 'outbound') AS colonists,
                            COUNT(*) FILTER (WHERE origin_planet_id = home.id) AS from_home
                     FROM fleets
                     WHERE user_id = $1 AND status IN ('outbound', 'holding', 'returning')
                 ) AS flying
                 WHERE account.id = $1",
                &[&user_id],
            )
            .await
            .map_err(text)?;
        let astrophysics: i32 = own.get("astrophysics");
        let mut around = BotSurroundings {
            trade_movement,
            on_vacation: own.get("vacation_mode"),
            restricted: own.get("restricted"),
            free_fleet_slots: (1 + i64::from(own.get::<_, i32>("computer"))
                - own.get::<_, i64>("total"))
            .min(rules.max_active_per_location - own.get::<_, i64>("from_home")),
            free_expedition_slots: i64::from(astrophysics.max(0).unsigned_abs().isqrt())
                - own.get::<_, i64>("expeditions"),
            free_colony_slots: planet_limit(astrophysics)
                - own.get::<_, i64>("planets")
                - own.get::<_, i64>("colonists"),
            expedition_position: rules.max_positions + 1,
            ..BotSurroundings::default()
        };
        if trade_movement.is_none() {
            around.free_fleet_slots = 0;
            around.free_expedition_slots = 0;
            around.free_colony_slots = 0;
        }
        around.avoid = transaction
            .query(
                "SELECT DISTINCT action_key FROM bot_turns
                 WHERE user_id = $1 AND state = 'refused'
                   AND created_at > now() - make_interval(
                       mins => CASE kind WHEN 'launch' THEN $3::INTEGER ELSE $2::INTEGER END)
                 ORDER BY action_key",
                &[&user_id, &AVOID_MINUTES, &AVOID_TARGET_MINUTES],
            )
            .await
            .map_err(text)?
            .iter()
            .map(|row| row.get(0))
            .collect();
        around.fleets = transaction
            .query(
                "SELECT fleet.mission_type, fleet.target_galaxy, fleet.target_system,
                        fleet.target_position,
                        COALESCE(jsonb_object_agg(ship.ship_type, ship.current_count)
                            FILTER (WHERE ship.current_count > 0), '{}') AS ships
                 FROM fleets AS fleet
                 LEFT JOIN fleet_mission_ships AS ship ON ship.fleet_id = fleet.id
                 WHERE fleet.user_id = $1
                   AND fleet.status IN ('outbound', 'holding', 'returning')
                 GROUP BY fleet.id ORDER BY fleet.id",
                &[&user_id],
            )
            .await
            .map_err(text)?
            .iter()
            .map(|row| BotFleetRow {
                mission: row.get(0),
                target: (row.get(1), row.get(2), row.get(3)),
                ships: row
                    .get::<_, Value>("ships")
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(ship, count)| Some((ship.clone(), count.as_i64()?)))
                    .collect(),
            })
            .collect();
        around.attacks = transaction
            .query(
                "SELECT target_planet_id,
                        GREATEST(0, EXTRACT(EPOCH FROM MIN(arrives_at) - now()))::BIGINT
                 FROM fleets
                 WHERE target_owner_id = $1 AND user_id <> $1 AND status = 'outbound'
                   AND mission_type IN ('attack', 'acs_attack', 'acs_join')
                   AND target_kind='planet' AND arrives_at > now() AND universe_id=$2
                   AND target_planet_id IN (SELECT id FROM planets WHERE user_id=$1 AND universe_id=$2)
                   AND $1 IN (SELECT hostile_fleet_watchers(fleets.id))
                 GROUP BY target_planet_id ORDER BY target_planet_id",
                &[&user_id,&universe_id],
            )
            .await
            .map_err(text)?
            .iter()
            .map(|row| (row.get(0), row.get(1)))
            .collect();
        let place = |row: &tokio_postgres::Row| (row.get(0), row.get(1), row.get(2));
        let (Some(galaxy), Some(system)) = (
            own.get::<_, Option<i32>>("galaxy"),
            own.get::<_, Option<i32>>("system"),
        ) else {
            return Ok(around);
        };
        let (from, to) = (system - reach, system + reach);
        if raids && !around.on_vacation && !around.restricted {
            // As `is_score_protected` judges at the launch.
            around.targets = transaction
                .query(
                    "SELECT planet.galaxy, planet.system, planet.position, planet.id,
                            (SELECT r.id FROM espionage_reports r
                             WHERE r.spy_id = $6 AND r.target_owner_id = owner.id
                               AND r.universe_id = $1 AND r.target_kind = 'planet'
                               AND (r.target_galaxy,r.target_system,r.target_position) =
                                   (planet.galaxy,planet.system,planet.position)
                               AND r.created_at BETWEEN now() - INTERVAL '30 minutes' AND now()
                             ORDER BY r.created_at DESC, r.id DESC LIMIT 1) AS report_id
                     FROM planets AS planet
                     JOIN users AS owner ON owner.id = planet.user_id
                     LEFT JOIN player_scores AS score ON score.user_id = owner.id
                     WHERE planet.universe_id = $1 AND planet.galaxy = $2
                       AND planet.system BETWEEN $3 AND $4 AND owner.id <> $6
                       AND NOT owner.vacation_mode AND NOT owner.is_banned
                       AND NOT ($7::BOOLEAN AND (
                           (COALESCE(score.total_score, 0) < $8
                            AND $10::BIGINT::NUMERIC * 1000
                                > $9::BIGINT * COALESCE(score.total_score, 0)::NUMERIC)
                           OR ($10 < $8
                               AND COALESCE(score.total_score, 0)::NUMERIC * 1000
                                   > $9 * $10::NUMERIC)))
                       AND NOT EXISTS (
                           SELECT 1 FROM fleets AS visit
                           WHERE visit.user_id = $6 AND visit.target_owner_id = owner.id
                             AND visit.mission_type = 'attack'
                             AND visit.departed_at > now() - INTERVAL '1 day')
                     ORDER BY ABS(planet.system - $5), planet.system, planet.position
                     LIMIT 12",
                    &[
                        &universe_id,
                        &galaxy,
                        &from,
                        &to,
                        &system,
                        &user_id,
                        &rules.noob_protection_enabled,
                        &rules.noob_protection_points,
                        &rules.noob_protection_multiplier_milli,
                        &own.get::<_, i64>("score"),
                    ],
                )
                .await
                .map_err(text)?
                .iter()
                .map(|row| BotTargetRow {
                    report_id: row.get("report_id"),
                    planet_id: row.get(3),
                    place: place(row),
                })
                .collect();
        }
        around.debris = transaction
            .query(
                "SELECT galaxy, system, position,
                        COALESCE(metal, 0)::BIGINT + COALESCE(crystal, 0)::BIGINT
                 FROM debris_fields
                 WHERE universe_id = $1 AND galaxy = $2 AND system BETWEEN $3 AND $4
                   AND COALESCE(metal, 0) + COALESCE(crystal, 0) >= 2000
                 ORDER BY ABS(system - $5), system, position LIMIT 5",
                &[&universe_id, &galaxy, &from, &to, &system],
            )
            .await
            .map_err(text)?
            .iter()
            .map(|row| (place(row), row.get(3)))
            .collect();
        if around.free_colony_slots > 0 {
            around.empty_places = transaction
                .query(
                    "SELECT $2::INTEGER, system, position
                     FROM generate_series(GREATEST(1, $3::INTEGER), LEAST($6, $4::INTEGER))
                              AS system
                     CROSS JOIN generate_series(4, LEAST(12, $7::INTEGER)) AS position
                     WHERE NOT EXISTS (
                         SELECT 1 FROM planets
                         WHERE planets.universe_id = $1 AND planets.galaxy = $2
                           AND planets.system = system.system
                           AND planets.position = position.position)
                     ORDER BY ABS(system - $5::INTEGER), system, ABS(position - 8), position
                     LIMIT 5",
                    &[
                        &universe_id,
                        &galaxy,
                        &from,
                        &to,
                        &system,
                        &rules.max_systems,
                        &rules.max_positions,
                    ],
                )
                .await
                .map_err(text)?
                .iter()
                .map(place)
                .collect();
        }
        transaction.commit().await.map_err(text)?;
        Ok(around)
    }
}

// --- Removal --------------------------------------------------------------------

impl Database {
    /// One step out of the game (BOT-010): fleets are called back, listings are
    /// withdrawn, and once nothing is under way the deletion of the account is
    /// requested. One admin must approve the request before the privacy worker
    /// erases the bot. `true` when the request has been made.
    pub async fn remove_bot_step(&self, turn: &BotTurn) -> DbResult<bool> {
        let account = turn.user_id.to_string();
        let mut under_way = false;
        for fleet in self.fleet_ids_under_way(turn.user_id).await?.into_iter() {
            under_way = true;
            if fleet.1 {
                // Any other refusal: it arrived meanwhile and comes home by itself.
                if let Err(FleetWriteError::Database(error)) = self
                    .recall_fleet(&account, turn.universe_id, &fleet.0.to_string())
                    .await
                {
                    return Err(error);
                }
            }
        }
        for listing in self.own_market_listings(turn.user_id).await.map_err(text)? {
            // Any other refusal: somebody accepted it, and its fleets are under way.
            if let Err(MarketError::Database(error)) =
                self.cancel_market_listing(turn.user_id, listing.id).await
            {
                return Err(error);
            }
        }
        if under_way || !self.fleet_ids_under_way(turn.user_id).await?.is_empty() {
            return Ok(false);
        }
        self.retire_bot_society(turn.user_id).await?;
        let asked = self
            .create_privacy_request(PrivacyRequestCreateInput {
                universe_id: turn.universe_id,
                user_id: turn.user_id,
                request_type: PrivacyRequestType::Erasure,
                idempotency_key: format!("bot-removal-{}", turn.user_id),
                request_source: "bot_removal".to_string(),
                requester_ip_digest: None,
                encrypted_payload: None,
                erasure_cooling_off_seconds: Some(0),
            })
            .await;
        match asked {
            // An erasure that staff asked for does the same.
            Ok(_) | Err(PrivacyError::Conflict(_)) => {}
            Err(error) => return Err(format!("{error:?}")),
        }
        let connection = turn.lock.as_ref().ok_or("the turn is over already")?;
        connection
            .execute(
                "UPDATE bots SET state = 'removed', removed_at = now() WHERE user_id = $1",
                &[&turn.user_id],
            )
            .await
            .map_err(text)?;
        Ok(true)
    }

    /// Fleets in flight, and whether each can be called back.
    async fn fleet_ids_under_way(&self, user_id: i32) -> DbResult<Vec<(i32, bool)>> {
        let client = self.pool.get().await.map_err(text)?;
        client
            .query(
                "SELECT id, status = 'outbound' AND recalled_at IS NULL
                            AND mission_type <> 'trade' AS outbound
                 FROM fleets
                 WHERE user_id = $1 AND status IN ('outbound', 'holding', 'returning')
                 ORDER BY id",
                &[&user_id],
            )
            .await
            .map(|rows| rows.iter().map(|row| (row.get(0), row.get(1))).collect())
            .map_err(text)
    }
}

// --- For staff --------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct BotRow {
    pub user_id: i32,
    pub username: String,
    pub show_badge: bool,
    pub universe_id: i64,
    pub personality: String,
    pub difficulty: i16,
    pub active_from_hour: i16,
    pub active_hours: i16,
    pub actions_per_hour: i16,
    pub capabilities: Capabilities,
    pub state: String,
    pub score: i64,
    pub planets: i64,
    pub worlds: Vec<Value>,
    pub turns: i64,
    pub next_turn_at_unix: i64,
    pub last_turn_at_unix: Option<i64>,
    pub failures: i32,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotUniverseRow {
    pub universe_id: i64,
    pub name: String,
    /// Effective configuration, independent of temporary operational pauses.
    pub enabled: bool,
    pub paused: bool,
    pub active: i64,
    pub bots_paused: i64,
    pub removing: i64,
    /// Turns more than a quarter of an hour late.
    pub late: i64,
    pub failing: i64,
    pub turns_last_hour: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BotTurnRow {
    pub turn: i64,
    pub kind: String,
    pub action: Value,
    pub why: String,
    pub state: String,
    pub detail: Option<String>,
    pub created_at_unix: i64,
}

impl Database {
    /// Bots by their number, after the one given.
    pub async fn list_bots(
        &self,
        universe_id: Option<i64>,
        state: Option<&str>,
        after: i32,
        limit: i64,
    ) -> DbResult<Vec<BotRow>> {
        let client = self.pool.get().await.map_err(text)?;
        client
            .query(
                "SELECT bot.*, account.username, account.show_bot_badge, account.universe_id,
                        COALESCE(score.total_score, 0)::BIGINT AS score,
                        ARRAY(SELECT jsonb_build_object('id', p.id, 'name', p.name,
                                  'galaxy', p.galaxy, 'system', p.system, 'position', p.position)
                              FROM planets p WHERE p.user_id = bot.user_id
                              ORDER BY p.id) AS worlds,
                        EXTRACT(EPOCH FROM bot.next_turn_at)::BIGINT AS next_turn_at_unix,
                        EXTRACT(EPOCH FROM bot.last_turn_at)::BIGINT AS last_turn_at_unix
                 FROM bots AS bot
                 JOIN users AS account ON account.id = bot.user_id
                 LEFT JOIN player_scores AS score ON score.user_id = bot.user_id
                 WHERE bot.user_id > $1
                   AND ($2::BIGINT IS NULL OR account.universe_id = $2)
                   AND (bot.state = $3 OR ($3::TEXT IS NULL AND bot.state <> 'removed'))
                 ORDER BY bot.user_id LIMIT $4",
                &[&after, &universe_id, &state, &limit.clamp(1, 200)],
            )
            .await
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        let worlds: Vec<Value> = row.get("worlds");
                        BotRow {
                            user_id: row.get("user_id"),
                            username: row.get("username"),
                            show_badge: row.get("show_bot_badge"),
                            universe_id: row.get("universe_id"),
                            personality: row.get("personality"),
                            difficulty: row.get("difficulty"),
                            active_from_hour: row.get("active_from_hour"),
                            active_hours: row.get("active_hours"),
                            actions_per_hour: row.get("actions_per_hour"),
                            capabilities: row.get::<_, Json<Capabilities>>("capabilities").0,
                            state: row.get("state"),
                            score: row.get("score"),
                            planets: worlds.len() as i64,
                            worlds,
                            turns: row.get("turns"),
                            next_turn_at_unix: row.get("next_turn_at_unix"),
                            last_turn_at_unix: row.get("last_turn_at_unix"),
                            failures: row.get("failures"),
                            last_error: row.get("last_error"),
                        }
                    })
                    .collect()
            })
            .map_err(text)
    }

    /// Whether bots play at all, and the figures of every universe.
    pub async fn bot_overview(&self) -> DbResult<(bool, Vec<BotUniverseRow>)> {
        let client = self.pool.get().await.map_err(text)?;
        let enabled = client
            .query_opt(
                "SELECT current_value = 'true' FROM config_parameters
                 WHERE parameter_key = 'bots.enabled'",
                &[],
            )
            .await
            .map_err(text)?
            .ok_or("the setting bots.enabled is missing")?
            .get(0);
        let rows = client
            .query(
                &format!("SELECT universe.id, universe.name, universe.bots_paused AS paused,
                        COALESCE(universe.game_settings ->> 'bots.enabled', 'true') = 'true' AS locally_enabled,
                        ({MAY_PLAY}) AS may_play,
                        COUNT(bot.*) FILTER (WHERE bot.state = 'active') AS active,
                        COUNT(bot.*) FILTER (WHERE bot.state = 'paused') AS bots_paused,
                        COUNT(bot.*) FILTER (WHERE bot.state = 'removing') AS removing,
                        COUNT(bot.*) FILTER (WHERE bot.state = 'active'
                            AND bot.next_turn_at < now() - INTERVAL '15 minutes') AS late,
                        COUNT(bot.*) FILTER (WHERE bot.state = 'active' AND bot.failures > 0)
                            AS failing,
                        (SELECT COUNT(*) FROM bot_turns AS turn
                         JOIN users AS player ON player.id = turn.user_id
                         WHERE player.universe_id = universe.id
                           AND turn.created_at > now() - INTERVAL '1 hour') AS turns_last_hour
                 FROM universes AS universe
                 LEFT JOIN users AS account
                   ON account.universe_id = universe.id AND account.is_bot
                 LEFT JOIN bots AS bot ON bot.user_id = account.id
                 WHERE universe.id > 0
                 GROUP BY universe.id ORDER BY universe.id"),
                &[],
            )
            .await
            .map_err(text)?;
        Ok((
            enabled,
            rows.iter()
                .map(|row| BotUniverseRow {
                    universe_id: row.get("id"),
                    name: row.get("name"),
                    enabled: enabled && row.get::<_, bool>("locally_enabled"),
                    paused: row.get("paused"),
                    active: row.get("active"),
                    bots_paused: row.get("bots_paused"),
                    removing: row.get("removing"),
                    late: if row.get("may_play") {
                        row.get("late")
                    } else {
                        0
                    },
                    failing: if row.get("may_play") {
                        row.get("failing")
                    } else {
                        0
                    },
                    turns_last_hour: row.get("turns_last_hour"),
                })
                .collect(),
        ))
    }

    /// The universe of a bot, and its latest turns.
    pub async fn bot_turns(
        &self,
        user_id: i32,
        limit: i64,
    ) -> DbResult<Option<(i64, Vec<BotTurnRow>)>> {
        let client = self.pool.get().await.map_err(text)?;
        let Some(universe) = client
            .query_opt(
                "SELECT account.universe_id FROM bots AS bot
                 JOIN users AS account ON account.id = bot.user_id WHERE bot.user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(text)?
        else {
            return Ok(None);
        };
        let rows = client
            .query(
                "SELECT turn, kind, action, why, state, detail,
                        EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix
                 FROM bot_turns WHERE user_id = $1 ORDER BY turn DESC LIMIT $2",
                &[&user_id, &limit.clamp(1, 200)],
            )
            .await
            .map_err(text)?;
        Ok(Some((
            universe.get(0),
            rows.iter()
                .map(|row| BotTurnRow {
                    turn: row.get("turn"),
                    kind: row.get("kind"),
                    action: row.get("action"),
                    why: row.get("why"),
                    state: row.get("state"),
                    detail: row.get("detail"),
                    created_at_unix: row.get("created_at_unix"),
                })
                .collect(),
        )))
    }
}
