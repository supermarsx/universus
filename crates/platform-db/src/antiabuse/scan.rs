//! From stored play to findings.

use std::collections::BTreeMap;

use deadpool_postgres::Transaction;
use game_antiabuse::{
    automation, one_sided_trade, pushing, shared_access, Finding, Mode, Rule, RuleKey,
    SharedAccess, Trades, Transfers,
};
use game_marketplace::Resource;
use serde_json::json;

use super::rules::RuleSet;
use super::AntiabusePass;
use crate::{Database, StaffError};

/// One pass at a time on a shard.
const PASS_LOCK: i64 = 7_614_882_175;

/// Whose play is looked at. A restricted account is left alone by law, and what
/// the game's own bots do is no offence (BOT-009).
const ACCUSABLE: &str = "NOT player.is_banned AND player.privacy_erased_at IS NULL
    AND NOT player.privacy_erasure_pending AND NOT player.privacy_restriction_active
    AND player.universe_id IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM bot_profiles AS bot WHERE bot.user_id = player.id)";

/// Since when play of `player` counts for rule $1: not what an earlier finding
/// about the same `about.other_id` covers, and nothing from before the last ban.
const COUNTED_SINCE: &str = "GREATEST(
    now() - make_interval(hours => $2::INTEGER),
    (SELECT MAX(covers_until) FROM antiabuse_findings AS earlier
     WHERE earlier.rule_key = $1 AND earlier.user_id = player.id
       AND COALESCE(earlier.other_id, 0) = COALESCE(about.other_id, 0)),
    (SELECT MAX(suspended_at) FROM account_suspensions AS ban
     WHERE ban.user_id = player.id))";

struct About {
    universe_id: i64,
    user_id: i32,
    other_id: Option<i32>,
}

/// Writes a finding down and puts it into the open case about the player, or
/// opens one. A rule on trial opens none (ANT-019).
async fn record(
    transaction: &Transaction<'_>,
    rule: &Rule,
    about: &About,
    finding: &Finding,
    pass: &mut AntiabusePass,
) -> Result<(), StaffError> {
    let is_trial = rule.mode != Mode::Active;
    let case_id: Option<i64> = if !is_trial && finding.opens_case(rule) {
        Some(
            transaction
                .query_one(
                    "INSERT INTO moderation_cases (universe_id, subject_kind, subject_id, accused_id)
                     VALUES ($1, 'anticheat', nextval('antiabuse_case_numbers'), $2)
                     ON CONFLICT (accused_id) WHERE subject_kind = 'anticheat' AND status = 'open'
                     DO UPDATE SET last_reported_at = now()
                     RETURNING id",
                    &[&about.universe_id, &about.user_id],
                )
                .await?
                .get("id"),
        )
    } else {
        None
    };
    // What the rule itself made less severe is for a person to judge.
    let action = if finding.severity < rule.severity && rule.action.bans() {
        game_antiabuse::RuleAction::Flag
    } else {
        rule.action
    };
    let written = transaction
        .execute(
            "INSERT INTO antiabuse_findings
                (universe_id, user_id, other_id, rule_key, rule_version, severity, action,
                 is_trial, evidence, covers_until, case_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now(), $10)
             ON CONFLICT DO NOTHING",
            &[
                &about.universe_id,
                &about.user_id,
                &about.other_id,
                &rule.key.as_str(),
                &rule.version,
                &finding.severity,
                &action.as_str(),
                &is_trial,
                &finding.evidence,
                &case_id,
            ],
        )
        .await?;
    if is_trial {
        pass.trials += written;
    } else {
        pass.findings += written;
    }
    Ok(())
}

/// Reference prices of the market for metal, crystal and deuterium.
fn prices() -> [i64; 3] {
    [Resource::Metal, Resource::Crystal, Resource::Deuterium].map(Resource::unit_value)
}

impl Database {
    pub(super) async fn scan_play(
        &self,
        rules: &RuleSet,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let alone: bool = transaction
            .query_one(
                "SELECT pg_try_advisory_xact_lock($1) AS alone",
                &[&PASS_LOCK],
            )
            .await?
            .get("alone");
        if !alone {
            pass.skipped = true;
            return Ok(());
        }
        let on = |key| {
            let rule = rules.get(key);
            (rule.mode != Mode::Off).then_some(rule)
        };
        if let Some(rule) = on(RuleKey::SharedAccess) {
            note_access(&transaction).await?;
            find_shared_access(&transaction, rule, pass).await?;
        }
        if let Some(rule) = on(RuleKey::Pushing) {
            self.find_pushing(&transaction, rule, pass).await?;
        }
        if let Some(rule) = on(RuleKey::OneSidedTrade) {
            self.find_one_sided_trades(&transaction, rule, pass).await?;
        }
        if let Some(rule) = on(RuleKey::Automation) {
            find_automation(&transaction, rule, pass).await?;
        }
        Ok(transaction.commit().await?)
    }

    /// Of all planets, for one day, at the reference price. `None` while the
    /// mines stand still for a vacation: that says nothing about the player.
    async fn daily_production_value(
        &self,
        transaction: &Transaction<'_>,
        user_id: i32,
    ) -> Result<Option<i64>, StaffError> {
        let mut sum = 0_i64;
        for planet in transaction
            .query("SELECT id FROM planets WHERE user_id = $1", &[&user_id])
            .await?
        {
            let projected = self
                .gameplay_resource_projection_for_user(
                    &user_id.to_string(),
                    &planet.get::<_, i32>("id").to_string(),
                )
                .await
                .map_err(StaffError::Database)?;
            // Gone since the list was read.
            let Some(rates) = projected else { continue };
            if rates.on_vacation {
                return Ok(None);
            }
            for (kind, hourly) in [
                (Resource::Metal, rates.metal_per_hour),
                (Resource::Crystal, rates.crystal_per_hour),
                (Resource::Deuterium, rates.deuterium_per_hour),
            ] {
                sum = sum.saturating_add(hourly.max(0).saturating_mul(24 * kind.unit_value()));
            }
        }
        Ok(Some(sum))
    }

    /// Transports that arrived at another player. A trade has its own fleets.
    async fn find_pushing(
        &self,
        transaction: &Transaction<'_>,
        rule: &Rule,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let [metal, crystal, deuterium] = prices();
        let rows = transaction
            .query(
                &format!(
                    "WITH delivery AS (
                        SELECT fleet.user_id, fleet.target_owner_id AS other_id,
                               fleet.arrival_resolved_at AS arrived_at,
                               COALESCE((fleet.result->'delivered'->>'metal')::NUMERIC, 0)
                                   * $4::BIGINT
                               + COALESCE((fleet.result->'delivered'->>'crystal')::NUMERIC, 0)
                                   * $5::BIGINT
                               + COALESCE((fleet.result->'delivered'->>'deuterium')::NUMERIC, 0)
                                   * $6::BIGINT AS worth
                        FROM fleets AS fleet
                        WHERE fleet.mission_type = 'transport'
                          AND fleet.arrival_resolved_at > now() - make_interval(hours => $3)
                          AND fleet.target_owner_id <> fleet.user_id
                          AND fleet.result ? 'delivered'
                     ), sent AS (
                        SELECT about.user_id, about.other_id, player.universe_id,
                               COUNT(*) AS transports, SUM(about.worth) AS sent_value
                        FROM delivery AS about
                        JOIN users AS player ON player.id = about.user_id
                        WHERE {ACCUSABLE} AND about.arrived_at > {COUNTED_SINCE}
                        GROUP BY about.user_id, about.other_id, player.universe_id
                     )
                     SELECT sent.*,
                        LEAST(sent_value, $7::BIGINT)::BIGINT AS sent_value_capped,
                        LEAST(GREATEST((
                            SELECT COALESCE(SUM(CASE WHEN delivery.user_id = sent.user_id
                                                     THEN worth ELSE -worth END), 0)
                            FROM delivery
                            WHERE delivery.user_id IN (sent.user_id, sent.other_id)
                              AND delivery.other_id IN (sent.user_id, sent.other_id)
                        ), -$7::BIGINT), $7::BIGINT)::BIGINT AS balance_value,
                        COALESCE((SELECT total_score FROM player_scores
                                  WHERE player_scores.user_id = sent.user_id), 0)::BIGINT
                            AS sender_points,
                        COALESCE((SELECT total_score FROM player_scores
                                  WHERE player_scores.user_id = sent.other_id), 0)::BIGINT
                            AS receiver_points
                     FROM sent WHERE sent_value > 0 ORDER BY user_id, other_id"
                ),
                &[
                    &rule.key.as_str(),
                    &rule.window_hours,
                    // At least the time the rule itself looks at.
                    &(rule.param("return_hours") as i32).max(rule.window_hours),
                    &metal,
                    &crystal,
                    &deuterium,
                    &MAX,
                ],
            )
            .await?;
        for row in rows {
            let mut seen = Transfers {
                transports: row.get("transports"),
                sent_value: row.get("sent_value_capped"),
                balance_value: row.get("balance_value"),
                daily_production_value: 0,
                sender_points: row.get("sender_points"),
                receiver_points: row.get("receiver_points"),
            };
            // Reading the production locks planets, so only if it can matter.
            if pushing(rule, seen).is_none() {
                continue;
            }
            let user_id = row.get("user_id");
            let Some(production) = self.daily_production_value(transaction, user_id).await? else {
                continue;
            };
            seen.daily_production_value = production;
            if let Some(finding) = pushing(rule, seen) {
                let about = About {
                    universe_id: row.get("universe_id"),
                    user_id,
                    other_id: row.get("other_id"),
                };
                record(transaction, rule, &about, &finding, pass).await?;
            }
        }
        Ok(())
    }

    /// The one who loses by the trades of a pair is the one asked about it.
    async fn find_one_sided_trades(
        &self,
        transaction: &Transaction<'_>,
        rule: &Rule,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let [metal, crystal, deuterium] = prices();
        let rows = transaction
            .query(
                &format!(
                    "WITH price (resource, value) AS (
                        VALUES ('metal', $3::BIGINT), ('crystal', $4::BIGINT),
                               ('deuterium', $5::BIGINT)
                     )
                     SELECT about.user_id, about.other_id, player.universe_id,
                            COUNT(*) AS trades,
                            LEAST(SUM(about.given), $6::BIGINT)::BIGINT AS given,
                            LEAST(SUM(about.received), $6::BIGINT)::BIGINT AS received
                     FROM market_listings AS listing
                     JOIN price AS offered ON offered.resource = listing.offered_resource
                     JOIN price AS wanted ON wanted.resource = listing.wanted_resource
                     CROSS JOIN LATERAL (VALUES
                        (listing.seller_id, listing.buyer_id,
                         listing.offered_amount::NUMERIC * offered.value,
                         listing.wanted_amount::NUMERIC * wanted.value),
                        (listing.buyer_id, listing.seller_id,
                         listing.wanted_amount::NUMERIC * wanted.value,
                         listing.offered_amount::NUMERIC * offered.value)
                     ) AS about (user_id, other_id, given, received)
                     JOIN users AS player ON player.id = about.user_id
                     WHERE listing.accepted_at > now() - make_interval(hours => $2)
                       AND listing.status IN ('under_way', 'completed')
                       AND about.other_id IS NOT NULL AND about.other_id <> about.user_id
                       AND {ACCUSABLE}
                       AND listing.accepted_at > {COUNTED_SINCE}
                     GROUP BY about.user_id, about.other_id, player.universe_id
                     HAVING SUM(about.given) > SUM(about.received)
                     ORDER BY about.user_id, about.other_id"
                ),
                &[
                    &rule.key.as_str(),
                    &rule.window_hours,
                    &metal,
                    &crystal,
                    &deuterium,
                    &MAX,
                ],
            )
            .await?;
        for row in rows {
            let mut seen = Trades {
                trades: row.get("trades"),
                given_value: row.get("given"),
                received_value: row.get("received"),
                daily_production_value: 0,
            };
            if one_sided_trade(rule, seen).is_none() {
                continue;
            }
            let user_id = row.get("user_id");
            let Some(production) = self.daily_production_value(transaction, user_id).await? else {
                continue;
            };
            seen.daily_production_value = production;
            if let Some(finding) = one_sided_trade(rule, seen) {
                let about = About {
                    universe_id: row.get("universe_id"),
                    user_id,
                    other_id: row.get("other_id"),
                };
                record(transaction, rule, &about, &finding, pass).await?;
            }
        }
        Ok(())
    }
}

/// Largest sum that is passed on. Beyond it nothing changes any more.
const MAX: i64 = i64::MAX / 1_000;

/// Keeps which networks and browsers were used today. A session only knows the
/// latest one.
async fn note_access(transaction: &Transaction<'_>) -> Result<(), StaffError> {
    transaction
        .execute(
            "INSERT INTO antiabuse_access (user_id, universe_id, day, network_digest, device_digest)
             SELECT DISTINCT player.id, player.universe_id,
                    (session.last_used_at AT TIME ZONE 'UTC')::DATE, session.ip_digest,
                    COALESCE(session.user_agent_digest, ''::BYTEA)
             FROM auth_sessions AS session
             JOIN users AS player ON player.id = session.user_id
             WHERE session.last_used_at > now() - INTERVAL '2 days'
               AND session.ip_digest IS NOT NULL
               AND player.universe_id IS NOT NULL AND player.privacy_erased_at IS NULL
               AND NOT player.privacy_erasure_pending AND NOT player.privacy_restriction_active
             ON CONFLICT DO NOTHING",
            &[],
        )
        .await?;
    Ok(())
}

/// Who was on which network, for `WITH`, and networks with several accounts.
const SEEN: &str = "seen AS (
            SELECT access.user_id, access.universe_id, access.day, access.network_digest,
                   access.device_digest
            FROM antiabuse_access AS access
            JOIN users AS person ON person.id = access.user_id
            WHERE access.day > (now() AT TIME ZONE 'UTC')::DATE
                    - LEAST(CEIL($2::INTEGER / 24.0)::INTEGER, 180)
              AND person.privacy_erased_at IS NULL AND NOT person.privacy_erasure_pending
              AND NOT person.privacy_restriction_active
        ), network AS (
            SELECT universe_id, network_digest, COUNT(DISTINCT user_id) AS accounts
            FROM seen GROUP BY universe_id, network_digest HAVING COUNT(DISTINCT user_id) > 1
        )";

/// ANT-002, ANT-007, ANT-008. One finding for a pair, about the younger account.
/// On a network with many accounts nothing is said about pairs.
async fn find_shared_access(
    transaction: &Transaction<'_>,
    rule: &Rule,
    pass: &mut AntiabusePass,
) -> Result<(), StaffError> {
    // A banned player cannot be asked, so then it is about the other account. Two
    // whom staff have looked at without finding anything are left alone.
    let pairs = transaction
        .query(
            &format!(
                "WITH {SEEN}, pair AS (
                    SELECT younger.user_id AS younger_id, older.user_id AS older_id,
                           younger.universe_id,
                           COUNT(DISTINCT younger.day) AS days,
                           COUNT(DISTINCT younger.day) FILTER (
                               WHERE younger.device_digest = older.device_digest
                                 AND octet_length(younger.device_digest) > 0
                           ) AS same_device_days,
                           MAX(network.accounts) AS accounts
                    FROM network
                    JOIN seen AS younger USING (universe_id, network_digest)
                    JOIN seen AS older USING (universe_id, network_digest, day)
                    WHERE network.accounts <= $4 AND older.user_id < younger.user_id
                    GROUP BY younger.user_id, older.user_id, younger.universe_id
                    HAVING COUNT(DISTINCT younger.day) >= $3
                 )
                 SELECT player.id AS user_id, partner.id AS other_id, pair.universe_id, pair.days,
                        pair.same_device_days, pair.accounts,
                        EXISTS (SELECT 1 FROM household_declarations
                                WHERE user_id = player.id
                                  AND declared_name = lower(partner.username))
                        AND EXISTS (SELECT 1 FROM household_declarations
                                    WHERE user_id = partner.id
                                      AND declared_name = lower(player.username)) AS declared
                 FROM pair
                 JOIN users AS young ON young.id = pair.younger_id
                 JOIN users AS player ON player.id =
                    CASE WHEN young.is_banned THEN pair.older_id ELSE pair.younger_id END
                 JOIN users AS partner ON partner.id =
                    CASE WHEN young.is_banned THEN pair.younger_id ELSE pair.older_id END
                 WHERE {ACCUSABLE}
                   AND NOT EXISTS (SELECT 1 FROM bot_profiles WHERE user_id = partner.id)
                   AND NOT EXISTS (
                       SELECT 1 FROM antiabuse_findings AS earlier
                       LEFT JOIN moderation_cases AS judged ON judged.id = earlier.case_id
                       WHERE earlier.rule_key = $1
                         AND earlier.user_id IN (player.id, partner.id)
                         AND earlier.other_id IN (player.id, partner.id)
                         AND (earlier.covers_until > now() - make_interval(hours => $2)
                              OR judged.decision = 'no_action')
                   )
                 ORDER BY player.id, partner.id"
            ),
            &[
                &rule.key.as_str(),
                &rule.window_hours,
                &rule.param("min_shared_days"),
                &rule.param("crowd_size"),
            ],
        )
        .await?;
    let crowds = transaction
        .query(
            &format!(
                "WITH {SEEN}
                 SELECT player.id AS user_id, NULL::INTEGER AS other_id, player.universe_id,
                        COUNT(DISTINCT seen.day) AS days, 0::BIGINT AS same_device_days,
                        MAX(network.accounts) AS accounts, FALSE AS declared
                 FROM network
                 JOIN seen USING (universe_id, network_digest)
                 JOIN users AS player ON player.id = seen.user_id
                 WHERE network.accounts > $4 AND {ACCUSABLE}
                   AND NOT EXISTS (
                       SELECT 1 FROM antiabuse_findings AS earlier
                       WHERE earlier.rule_key = $1 AND earlier.user_id = player.id
                         AND earlier.other_id IS NULL
                         AND earlier.covers_until > now() - make_interval(hours => $2)
                   )
                 GROUP BY player.id
                 HAVING COUNT(DISTINCT seen.day) >= $3
                 ORDER BY player.id"
            ),
            &[
                &rule.key.as_str(),
                &rule.window_hours,
                &rule.param("min_shared_days"),
                &rule.param("crowd_size"),
            ],
        )
        .await?;
    for row in pairs.iter().chain(&crowds) {
        let seen = SharedAccess {
            days: row.get("days"),
            same_device_days: row.get("same_device_days"),
            accounts_on_network: row.get("accounts"),
            declared: row.get("declared"),
        };
        if let Some(finding) = shared_access(rule, seen) {
            let about = About {
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                other_id: row.get("other_id"),
            };
            record(transaction, rule, &about, &finding, pass).await?;
        }
    }
    Ok(())
}

/// Fleets, research and shipyard orders. A building may have waited in the
/// queue and started by itself, and the fleets of a trade leave when somebody
/// else accepts it, so neither says when the player was there.
async fn find_automation(
    transaction: &Transaction<'_>,
    rule: &Rule,
    pass: &mut AntiabusePass,
) -> Result<(), StaffError> {
    let rows = transaction
        .query(
            &format!(
                "WITH action AS (
                    SELECT user_id, EXTRACT(EPOCH FROM departed_at)::BIGINT AS at
                    FROM fleets
                    WHERE departed_at > now() - make_interval(hours => $2)
                      AND mission_type <> 'trade'
                    UNION
                    SELECT user_id, EXTRACT(EPOCH FROM start_time)::BIGINT
                    FROM research_queue
                    UNION
                    SELECT COALESCE(moons.user_id, planets.user_id),
                           EXTRACT(EPOCH FROM queue.start_time)::BIGINT
                    FROM shipyard_queue AS queue
                    LEFT JOIN planets ON planets.id = queue.planet_id
                    LEFT JOIN moons ON moons.id = queue.moon_id
                 ), watched AS (
                    SELECT player.id, player.universe_id,
                           EXTRACT(EPOCH FROM {COUNTED_SINCE})::BIGINT AS since
                    FROM users AS player
                    CROSS JOIN (SELECT NULL::INTEGER AS other_id) AS about
                    WHERE {ACCUSABLE}
                 )
                 SELECT watched.id AS user_id, watched.universe_id,
                        array_agg(action.at ORDER BY action.at) AS times
                 FROM action JOIN watched ON watched.id = action.user_id
                 WHERE action.at > watched.since
                 GROUP BY watched.id, watched.universe_id
                 HAVING COUNT(*) >= $3 ORDER BY watched.id"
            ),
            &[
                &rule.key.as_str(),
                &rule.window_hours,
                &rule.param("min_actions"),
            ],
        )
        .await?;
    for row in rows {
        let times: Vec<i64> = row.get("times");
        if let Some(finding) = automation(rule, &times) {
            let about = About {
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                other_id: None,
            };
            record(transaction, rule, &about, &finding, pass).await?;
        }
    }
    Ok(())
}

/// Names and figures of a finding for the evidence of a ban.
pub(super) fn cited(row: &tokio_postgres::Row) -> serde_json::Value {
    json!(BTreeMap::from([
        ("id", json!(row.get::<_, i64>("id"))),
        ("ruleKey", json!(row.get::<_, String>("rule_key"))),
        ("ruleVersion", json!(row.get::<_, i32>("rule_version"))),
        ("severity", json!(row.get::<_, i32>("severity"))),
        ("otherId", json!(row.get::<_, Option<i32>>("other_id"))),
        ("foundAtUnix", json!(row.get::<_, i64>("found_at_unix"))),
        ("evidence", row.get("evidence")),
    ]))
}
