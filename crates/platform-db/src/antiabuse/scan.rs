//! From stored play to findings.

use std::collections::BTreeMap;

use deadpool_postgres::Transaction;
use game_antiabuse::{
    alliance_treasury, automation, one_sided_trade, passages, pushing, shared_access, Finding,
    LedgerLine, Mode, Movement, Rule, RuleAction, RuleKey, SharedAccess, Trades, Transfers,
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
    AND player.universe_id IS NOT NULL AND NOT player.is_bot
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
        RuleAction::Flag
    } else {
        rule.action
    };
    let written = transaction
        .execute(
            "INSERT INTO antiabuse_findings
                (universe_id, user_id, other_id, rule_key, rule_version, severity, action,
                 is_trial, evidence, covers_until, case_id, is_strong)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now(), $10, $11)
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
                &rule.strong_evidence,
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
        // Of transfers and trades only those that are new since the last pass, with
        // some time for transactions that took long to commit. Knowing the
        // production of a player is expensive, and an old transfer that was no
        // breach does not become one. The first pass of a shard, or one after a
        // long stop, goes back six hours, so that it ends in good time.
        let new_since: i64 = transaction
            .query_one(
                "SELECT EXTRACT(EPOCH FROM GREATEST(
                            now() - INTERVAL '6 hours',
                            (SELECT looked_at - INTERVAL '15 minutes' FROM antiabuse_scan_state)
                        ))::BIGINT AS at",
                &[],
            )
            .await?
            .get("at");
        let on = |key| {
            let rule = rules.get(key);
            (rule.mode != Mode::Off).then_some(rule)
        };
        if let Some(rule) = on(RuleKey::SharedAccess) {
            note_access(&transaction).await?;
            find_shared_access(&transaction, rule, pass).await?;
        }
        if let Some(rule) = on(RuleKey::Pushing) {
            self.find_pushing(&transaction, rule, new_since, pass)
                .await?;
        }
        if let Some(rule) = on(RuleKey::OneSidedTrade) {
            self.find_one_sided_trades(&transaction, rule, new_since, pass)
                .await?;
        }
        if let Some(rule) = on(RuleKey::AllianceTreasury) {
            self.find_treasury_passages(&transaction, rule, new_since, pass)
                .await?;
        }
        if let Some(rule) = on(RuleKey::Automation) {
            find_automation(&transaction, rule, pass).await?;
        }
        // The start of this transaction, so before anything it read.
        transaction
            .execute(
                "INSERT INTO antiabuse_scan_state (looked_at) VALUES (now())
                 ON CONFLICT (only_row) DO UPDATE SET looked_at = EXCLUDED.looked_at",
                &[],
            )
            .await?;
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
        new_since: i64,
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
                        HAVING MAX(about.arrived_at) > to_timestamp($8::BIGINT)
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
                    &new_since,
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

    /// Resources that one member paid into the treasury and another one took out.
    /// It is about the one who took them: a deposit alone is what everybody does.
    async fn find_treasury_passages(
        &self,
        transaction: &Transaction<'_>,
        rule: &Rule,
        new_since: i64,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let known_for = (rule.param("deposit_hours") as i32).max(rule.window_hours);
        let rows = transaction
            .query(
                "SELECT entry.alliance_id, entry.user_id, entry.kind,
                        entry.metal, entry.crystal, entry.deuterium,
                        entry.metal_after, entry.crystal_after, entry.deuterium_after,
                        (EXTRACT(EPOCH FROM entry.created_at) * 1000)::BIGINT AS at
                 FROM alliance_treasury_entries AS entry
                 WHERE entry.created_at > now() - make_interval(hours => $2)
                   AND entry.alliance_id IN (
                       SELECT alliance_id FROM alliance_treasury_entries
                       WHERE kind IN ('withdrawal', 'payout')
                         AND created_at > now() - make_interval(hours => $1))
                 ORDER BY entry.alliance_id, entry.id",
                &[&rule.window_hours, &known_for],
            )
            .await?;
        let mut ledgers: BTreeMap<i32, Vec<LedgerLine>> = BTreeMap::new();
        for row in &rows {
            let movement = match row.get::<_, &str>("kind") {
                "deposit" => Movement::Deposit,
                "refund" => Movement::Refund,
                _ => Movement::Withdrawal,
            };
            ledgers
                .entry(row.get("alliance_id"))
                .or_default()
                .push(LedgerLine {
                    at: row.get("at"),
                    player: row.get("user_id"),
                    movement,
                    amounts: ["metal", "crystal", "deuterium"].map(|name| row.get(name)),
                    after: ["metal_after", "crystal_after", "deuterium_after"]
                        .map(|name| row.get(name)),
                });
        }
        // By receiver and giver. The two may have changed the alliance.
        let mut pairs: BTreeMap<(i32, i32), Vec<(i64, i64)>> = BTreeMap::new();
        for ledger in ledgers.values() {
            for passage in passages(ledger, prices()) {
                pairs
                    .entry((passage.to, passage.from))
                    .or_default()
                    .push((passage.at, passage.value));
            }
        }
        let (receivers, givers): (Vec<i32>, Vec<i32>) = pairs
            .iter()
            .filter(|(_, received)| received.iter().any(|(at, _)| *at > new_since * 1_000))
            .map(|(pair, _)| *pair)
            .unzip();
        let rows = transaction
            .query(
                &format!(
                    "SELECT player.id AS user_id, about.other_id, player.universe_id,
                            (EXTRACT(EPOCH FROM {COUNTED_SINCE}) * 1000)::BIGINT AS since,
                            COALESCE(giver.total_score, 0)::BIGINT AS giver_points,
                            COALESCE(receiver.total_score, 0)::BIGINT AS receiver_points
                     FROM UNNEST($3::INTEGER[], $4::INTEGER[]) AS about (user_id, other_id)
                     JOIN users AS player ON player.id = about.user_id
                     LEFT JOIN player_scores AS giver ON giver.user_id = about.other_id
                     LEFT JOIN player_scores AS receiver ON receiver.user_id = player.id
                     WHERE {ACCUSABLE}
                     ORDER BY player.id, about.other_id"
                ),
                &[&rule.key.as_str(), &rule.window_hours, &receivers, &givers],
            )
            .await?;
        // One giver may have paid for several.
        let mut productions: BTreeMap<i32, Option<i64>> = BTreeMap::new();
        for row in rows {
            let (user_id, giver_id): (i32, i32) = (row.get("user_id"), row.get("other_id"));
            let received = &pairs[&(user_id, giver_id)];
            let since: i64 = row.get("since");
            let sum = |values: &mut dyn Iterator<Item = i64>| -> i64 {
                values.fold(0, i64::saturating_add).min(MAX)
            };
            let counted = || received.iter().filter(|(at, _)| *at > since);
            let back = pairs.get(&(giver_id, user_id));
            let mut seen = Transfers {
                transports: counted().count() as i64,
                sent_value: sum(&mut counted().map(|(_, value)| *value)),
                balance_value: sum(&mut received.iter().map(|(_, value)| *value))
                    - sum(&mut back.into_iter().flatten().map(|(_, value)| *value)),
                daily_production_value: 0,
                sender_points: row.get("giver_points"),
                receiver_points: row.get("receiver_points"),
            };
            if alliance_treasury(rule, seen).is_none() {
                continue;
            }
            let production = match productions.get(&giver_id) {
                Some(known) => *known,
                None => {
                    let read = self.daily_production_value(transaction, giver_id).await?;
                    productions.insert(giver_id, read);
                    read
                }
            };
            let Some(production) = production else {
                continue;
            };
            seen.daily_production_value = production;
            if let Some(finding) = alliance_treasury(rule, seen) {
                let about = About {
                    universe_id: row.get("universe_id"),
                    user_id,
                    other_id: Some(giver_id),
                };
                record(transaction, rule, &about, &finding, pass).await?;
            }
        }
        Ok(())
    }

    /// The one who loses by the trades of a pair is the one asked about it. A
    /// bot cannot be asked, so then it is the person who gains by them. Trades
    /// with a bot, in either direction, are only noted.
    async fn find_one_sided_trades(
        &self,
        transaction: &Transaction<'_>,
        rule: &Rule,
        new_since: i64,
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
                            giver.id AS giver_id, giver.is_bot AS from_bot,
                            partner.is_bot AS with_bot,
                            COUNT(*) AS trades,
                            LEAST(SUM(side.given), $6::BIGINT)::BIGINT AS given,
                            LEAST(SUM(side.received), $6::BIGINT)::BIGINT AS received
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
                     ) AS side (giver_id, receiver_id, given, received)
                     JOIN users AS giver ON giver.id = side.giver_id
                     CROSS JOIN LATERAL (SELECT
                        CASE WHEN giver.is_bot THEN side.receiver_id ELSE giver.id END,
                        CASE WHEN giver.is_bot THEN giver.id ELSE side.receiver_id END
                     ) AS about (user_id, other_id)
                     JOIN users AS player ON player.id = about.user_id
                     JOIN users AS partner ON partner.id = about.other_id
                     WHERE listing.accepted_at > now() - make_interval(hours => $2)
                       AND listing.status IN ('under_way', 'completed')
                       AND about.other_id IS NOT NULL AND about.other_id <> about.user_id
                       AND {ACCUSABLE}
                       AND listing.accepted_at > {COUNTED_SINCE}
                     GROUP BY about.user_id, about.other_id, player.universe_id, giver.id,
                              partner.is_bot
                     HAVING SUM(side.given) > SUM(side.received)
                        AND MAX(listing.accepted_at) > to_timestamp($7::BIGINT)
                     ORDER BY about.user_id, about.other_id"
                ),
                &[
                    &rule.key.as_str(),
                    &rule.window_hours,
                    &metal,
                    &crystal,
                    &deuterium,
                    &MAX,
                    &new_since,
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
            let giver_id = row.get("giver_id");
            let Some(production) = self.daily_production_value(transaction, giver_id).await? else {
                continue;
            };
            seen.daily_production_value = production;
            if let Some(mut finding) = one_sided_trade(rule, seen) {
                // A bot that trades badly is our own mistake, and nobody gains by
                // what a person gives to one. So this is only noted: it opens no
                // case, and without one it cannot count towards a ban.
                let mut rule = rule.clone();
                if row.get("from_bot") {
                    // Given by the bot, received by the person.
                    finding.evidence["fromBot"] = json!(true);
                }
                if row.get("with_bot") {
                    finding.severity = 1;
                    rule.action = RuleAction::Note;
                    rule.strong_evidence = false;
                }
                let about = About {
                    universe_id: row.get("universe_id"),
                    user_id,
                    other_id: row.get("other_id"),
                };
                record(transaction, &rule, &about, &finding, pass).await?;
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
                   AND NOT partner.is_bot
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

/// Fleets, research, and orders to shipyards when they were given. A building may have waited in the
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
                    WHERE start_time > (now() - make_interval(hours => $2))::TIMESTAMP
                    UNION
                    SELECT COALESCE(moons.user_id, planets.user_id),
                           EXTRACT(EPOCH FROM queue.ordered_at)::BIGINT
                    FROM shipyard_queue AS queue
                    LEFT JOIN planets ON planets.id = queue.planet_id
                    LEFT JOIN moons ON moons.id = queue.moon_id
                    WHERE queue.ordered_at > now() - make_interval(hours => $2)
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
        ("isStrong", json!(row.get::<_, bool>("is_strong"))),
        ("verdict", json!(row.get::<_, Option<String>>("verdict"))),
        ("otherId", json!(row.get::<_, Option<i32>>("other_id"))),
        ("foundAtUnix", json!(row.get::<_, i64>("found_at_unix"))),
        ("evidence", row.get("evidence")),
    ]))
}
