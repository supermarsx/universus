//! From stored play to findings. Every function here looks at a few players or
//! alliances and says which was the last; `slices` calls them until all are done.

use std::collections::{BTreeMap, BTreeSet};

use deadpool_postgres::Transaction;
use game_antiabuse::{
    alliance_treasury, automation, may_ban_unseen, occasions, one_sided_trade, passages, pushing,
    shared_access, without_agents, Dealt, Exchange, Finding, LedgerLine, Mode, Movement, Rule,
    RuleAction, RuleKey, SharedAccess, Sums, Trades, Transfers, Way,
};
use game_marketplace::Resource;
use serde_json::json;

use super::rules::RuleSet;
use super::AntiabusePass;
use crate::gameplay::settle::hourly_income;
use crate::StaffError;

/// Whose play is looked at. A restricted account is left alone by law, and what
/// the game's own bots do is no offence (BOT-009).
const ACCUSABLE: &str = "NOT player.is_banned AND player.privacy_erased_at IS NULL
    AND NOT player.privacy_erasure_pending AND NOT player.privacy_restriction_active
    AND player.universe_id IS NOT NULL AND NOT player.is_bot
    AND NOT EXISTS (SELECT 1 FROM bot_profiles AS bot WHERE bot.user_id = player.id)";

/// Until when play of `player` is settled for rule $1, by an earlier finding
/// about the same `about.other_id` or by the last ban. In microseconds.
const COVERED: &str = "(EXTRACT(EPOCH FROM GREATEST(
    (SELECT MAX(covers_until) FROM antiabuse_findings AS earlier
     WHERE earlier.rule_key = $1 AND earlier.user_id = player.id
       AND COALESCE(earlier.other_id, 0) = COALESCE(about.other_id, 0)),
    (SELECT MAX(suspended_at) FROM account_suspensions AS ban
     WHERE ban.user_id = player.id))) * 1000000)::BIGINT";

/// The same for the rhythm of `player`, for each level of what was found, in
/// seconds. What was found before levels were written down has settled all.
const DEALT: &str = "(SELECT
    COALESCE(CEIL(EXTRACT(EPOCH FROM MAX(earlier.covers_until)
        FILTER (WHERE earlier.evidence->>'level' = 'note'))), 0)::BIGINT AS note,
    COALESCE(CEIL(EXTRACT(EPOCH FROM MAX(earlier.covers_until)
        FILTER (WHERE earlier.evidence->>'level' = 'case'))), 0)::BIGINT AS case_until,
    COALESCE(CEIL(EXTRACT(EPOCH FROM GREATEST(
        MAX(earlier.covers_until)
            FILTER (WHERE COALESCE(earlier.evidence->>'level', '') NOT IN ('note', 'case')),
        (SELECT MAX(suspended_at) FROM account_suspensions AS ban
         WHERE ban.user_id = player.id)))), 0)::BIGINT AS beyond_a_person
    FROM antiabuse_findings AS earlier
    WHERE earlier.rule_key = $1 AND earlier.user_id = player.id)";

/// Largest sum that is passed on. Beyond it nothing changes any more.
pub(super) const MAX: i64 = i64::MAX / 1_000;
pub(super) const HOUR: i64 = 3_600 * 1_000_000;

/// The time that a pass looks at, in microseconds since 1970.
#[derive(Debug, Clone, Copy)]
pub(super) struct Span {
    pub(super) from: i64,
    pub(super) until: i64,
}

/// The place of a slice in its stage.
pub(super) struct Batch {
    pub(super) after: i32,
    pub(super) size: i64,
    /// The last account or alliance of this batch, once it is known.
    pub(super) last: Option<i32>,
    /// More may follow.
    pub(super) is_full: bool,
}

impl Batch {
    pub(super) fn take(&mut self, rows: &[tokio_postgres::Row]) -> Vec<i32> {
        let ids: Vec<i32> = rows.iter().map(|row| row.get(0)).collect();
        self.last = ids.last().copied();
        self.is_full = ids.len() as i64 == self.size;
        ids
    }
}

/// Who was on the networks of the accounts in $3, for `WITH`, and which of
/// those networks have several accounts.
const SEEN: &str = "mine AS (
            SELECT DISTINCT universe_id, network_digest FROM antiabuse_access
            WHERE user_id = ANY($3::INTEGER[])
              AND day > (now() AT TIME ZONE 'UTC')::DATE
                    - LEAST(CEIL($2::INTEGER / 24.0)::INTEGER, 180)
        ), seen AS (
            SELECT access.user_id, access.universe_id, access.day, access.network_digest,
                   access.device_digest
            FROM mine
            JOIN antiabuse_access AS access USING (universe_id, network_digest)
            JOIN users AS person ON person.id = access.user_id
            WHERE access.day > (now() AT TIME ZONE 'UTC')::DATE
                    - LEAST(CEIL($2::INTEGER / 24.0)::INTEGER, 180)
              AND person.privacy_erased_at IS NULL AND NOT person.privacy_erasure_pending
              AND NOT person.privacy_restriction_active
        ), network AS (
            SELECT universe_id, network_digest, COUNT(DISTINCT user_id) AS accounts
            FROM seen GROUP BY universe_id, network_digest HAVING COUNT(DISTINCT user_id) > 1
        )";

pub(super) struct Look<'a> {
    pub(super) transaction: &'a Transaction<'a>,
    pub(super) rules: &'a RuleSet,
    pub(super) book: &'a super::rules::RuleBook,
    pub(super) span: Span,
}

pub(super) struct About {
    pub(super) universe_id: i64,
    pub(super) user_id: i32,
    pub(super) other_id: Option<i32>,
    /// What happened until then is part of the finding.
    pub(super) covers_until: i64,
}

/// One that a rule may accuse, perhaps together with another.
pub(super) struct Accused {
    pub(super) user_id: i32,
    pub(super) other_id: Option<i32>,
    pub(super) universe_id: i64,
    /// Until when an earlier finding or a ban has settled it, in microseconds.
    pub(super) covered: Option<i64>,
}

/// What passed between two accounts, by who gave and who took.
pub(super) type History = BTreeMap<(i32, i32), Vec<Exchange>>;

fn pass_on(history: &mut History, at: i64, from: i32, to: i32, given: i64, received: i64) {
    for (pair, given, received) in [((from, to), given, received), ((to, from), received, given)] {
        history.entry(pair).or_default().push(Exchange {
            at,
            given,
            received,
        });
    }
}

/// Reference prices of the market for metal, crystal and deuterium.
pub(super) fn prices() -> [i64; 3] {
    [Resource::Metal, Resource::Crystal, Resource::Deuterium].map(Resource::unit_value)
}

impl Look<'_> {
    /// The rule, unless staff switched it off.
    pub(super) fn rule(&self, key: RuleKey) -> Option<&Rule> {
        let rule = self.rules.get(key);
        (rule.mode != Mode::Off).then_some(rule)
    }

    /// Writes a finding down. A severe one, or the last of several notes, goes
    /// into the open case about the player or opens one, with the notes that led
    /// to it. A rule on trial opens none (ANT-019).
    pub(super) async fn record(
        &self,
        rule: &Rule,
        about: &About,
        finding: Finding,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        // A transfer can predate an account move. Never apply the former world's rules.
        if !std::ptr::eq(self.rules, self.book.for_world(about.universe_id)) {
            return Ok(());
        }
        let is_trial = rule.mode != Mode::Active;
        let may_ban_unseen = may_ban_unseen(rule.key, &finding.evidence);
        // What the rule itself made less severe, or what a person could have done,
        // is for a person to judge.
        let action = if rule.action.bans() && (finding.severity < rule.severity || !may_ban_unseen)
        {
            RuleAction::Flag
        } else {
            rule.action
        };
        let repeated = self.rules.get(RuleKey::RepeatedNotes);
        let mut is_strong = rule.strong_evidence && may_ban_unseen;
        let mut finding = finding;
        if !is_trial && finding.adds_up(rule) {
            let earlier = self
                .transaction
                .query_one(
                    "SELECT COUNT(*) AS notes,
                            COALESCE(SUM((note.evidence->>'percentOfProduction')::BIGINT), 0)::BIGINT
                                AS percent_given
                     FROM antiabuse_findings AS note
                     LEFT JOIN moderation_cases AS dealt_with ON dealt_with.id = note.case_id
                     WHERE note.user_id = $1 AND note.rule_key = $2
                       AND COALESCE(note.other_id, 0) = COALESCE($3::INTEGER, 0)
                       AND NOT note.is_trial AND note.severity > 1
                       AND note.verdict IS DISTINCT FROM 'dismissed'
                       AND note.covers_until > 'epoch'::TIMESTAMPTZ
                           + $4::BIGINT * INTERVAL '1 microsecond' - make_interval(hours => $5)
                       AND (note.case_id IS NULL OR dealt_with.status = 'open')",
                    &[
                        &about.user_id,
                        &rule.key.as_str(),
                        &about.other_id,
                        &about.covers_until,
                        &repeated.window_hours,
                    ],
                )
                .await?;
            let raised = finding.clone().raised(
                repeated,
                earlier.get("notes"),
                earlier.get("percent_given"),
            );
            if let Some(raised) = raised {
                finding = raised;
                // Many weak signs are not a strong one: no ban without a person.
                is_strong = false;
            }
        }
        let case_id: Option<i64> = if is_trial {
            None
        } else if finding.opens_case(rule) {
            Some(
                self.transaction
                    .query_one(
                        "INSERT INTO moderation_cases
                            (universe_id, subject_kind, subject_id, accused_id)
                         VALUES ($1, 'anticheat', nextval('antiabuse_case_numbers'), $2)
                         ON CONFLICT (accused_id)
                            WHERE subject_kind = 'anticheat' AND status = 'open'
                         DO UPDATE SET last_reported_at = now()
                         RETURNING id",
                        &[&about.universe_id, &about.user_id],
                    )
                    .await?
                    .get("id"),
            )
        } else {
            self.transaction
                .query_opt(
                    "SELECT id FROM moderation_cases
                     WHERE accused_id = $1 AND subject_kind = 'anticheat' AND status = 'open'",
                    &[&about.user_id],
                )
                .await?
                .map(|row| row.get("id"))
        };
        let written = self
            .transaction
            .execute(
                "INSERT INTO antiabuse_findings
                    (universe_id, user_id, other_id, rule_key, rule_version, severity, action,
                     is_trial, evidence, covers_until, case_id, is_strong)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                         'epoch'::TIMESTAMPTZ + $10::BIGINT * INTERVAL '1 microsecond', $11, $12)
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
                    &about.covers_until,
                    &case_id,
                    &is_strong,
                ],
            )
            .await?;
        if finding.opens_case(rule) && !is_trial {
            self.transaction
                .execute(
                    "UPDATE antiabuse_findings SET case_id = $2
                     WHERE user_id = $1 AND case_id IS NULL AND NOT is_trial
                       AND found_at > now() - make_interval(hours => $3)",
                    &[&about.user_id, &case_id, &repeated.window_hours],
                )
                .await?;
        }
        if is_trial {
            pass.trials += written;
        } else {
            pass.findings += written;
        }
        Ok(())
    }

    /// Of these accounts, each with the other one that it is about, those that the
    /// rule may accuse.
    pub(super) async fn accused(
        &self,
        rule: &Rule,
        about: &[(i32, Option<i32>)],
    ) -> Result<Vec<Accused>, StaffError> {
        let (accounts, others): (Vec<i32>, Vec<Option<i32>>) = about.iter().copied().unzip();
        let rows = self
            .transaction
            .query(
                &format!(
                    "SELECT player.id AS user_id, about.other_id, player.universe_id,
                            {COVERED} AS covered
                     FROM UNNEST($2::INTEGER[], $3::INTEGER[]) AS about (user_id, other_id)
                     JOIN users AS player ON player.id = about.user_id
                     WHERE {ACCUSABLE}
                     ORDER BY player.id, about.other_id"
                ),
                &[&rule.key.as_str(), &accounts, &others],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| Accused {
                user_id: row.get("user_id"),
                other_id: row.get("other_id"),
                universe_id: row.get("universe_id"),
                covered: row.get("covered"),
            })
            .collect())
    }

    /// Of these accounts, those that the rule may accuse of how they are played:
    /// account, universe, the last note, and until when it is dealt with.
    pub(super) async fn players_to_watch(
        &self,
        rule: &Rule,
        accounts: &[i32],
    ) -> Result<Vec<(i32, i64, i64, i64)>, StaffError> {
        let rows = self
            .transaction
            .query(
                &format!(
                    "SELECT player.id, player.universe_id, dealt.note,
                            GREATEST(dealt.case_until, dealt.beyond_a_person) AS dealt_until
                     FROM users AS player CROSS JOIN LATERAL {DEALT} AS dealt
                     WHERE player.id = ANY($2) AND {ACCUSABLE} ORDER BY player.id"
                ),
                &[&rule.key.as_str(), &accounts],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3)))
            .collect())
    }

    /// The accounts that come next, whatever they did.
    pub(super) async fn next_accounts(&self, batch: &mut Batch) -> Result<Vec<i32>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT id FROM users WHERE id > $1 ORDER BY id LIMIT $2",
                &[&batch.after, &batch.size],
            )
            .await?;
        Ok(batch.take(&rows))
    }

    /// Looks at what passed between each two accounts, at the moment of every
    /// transfer in the span.
    async fn judge_pairs(
        &self,
        rule: &Rule,
        history: &History,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        if rule.mode == Mode::Off {
            return Ok(());
        }
        // Whoever took from a treasury is asked about it: a deposit alone is what
        // everybody does. Otherwise it is the one who gave, but a bot cannot be
        // asked, so for its trades it is the person who gained by them.
        let about_taker = rule.key == RuleKey::AllianceTreasury;
        let pairs: Vec<(i32, i32)> = history
            .iter()
            .filter(|(_, exchanges)| {
                exchanges
                    .iter()
                    .any(|exchange| exchange.at > self.span.from && exchange.given > 0)
            })
            .map(|(pair, _)| *pair)
            .collect();
        if pairs.is_empty() {
            return Ok(());
        }
        let bots = if rule.key == RuleKey::OneSidedTrade {
            self.bots_among(&pairs).await?
        } else {
            BTreeSet::new()
        };
        let givers: Vec<i32> = pairs.iter().map(|pair| pair.0).collect();
        let (accused, others): (Vec<i32>, Vec<i32>) = pairs
            .iter()
            .map(|(giver, taker)| {
                if about_taker || bots.contains(giver) {
                    (*taker, *giver)
                } else {
                    (*giver, *taker)
                }
            })
            .unzip();
        let rows = self
            .transaction
            .query(
                &format!(
                    "SELECT player.id AS user_id, about.other_id, about.giver_id, player.universe_id,
                            {COVERED} AS covered,
                            COALESCE(own.total_score, 0)::BIGINT AS own_points,
                            COALESCE(others.total_score, 0)::BIGINT AS other_points
                     FROM UNNEST($2::INTEGER[], $3::INTEGER[], $4::INTEGER[])
                        AS about (user_id, other_id, giver_id)
                     JOIN users AS player ON player.id = about.user_id
                     LEFT JOIN player_scores AS own ON own.user_id = player.id
                     LEFT JOIN player_scores AS others ON others.user_id = about.other_id
                     WHERE {ACCUSABLE}
                     ORDER BY player.id, about.other_id, about.giver_id"
                ),
                &[&rule.key.as_str(), &accused, &others, &givers],
            )
            .await?;
        let balance_hours = match rule.key {
            RuleKey::Pushing => rule.param("return_hours"),
            RuleKey::AllianceTreasury => rule.param("deposit_hours"),
            _ => i64::from(rule.window_hours),
        };
        let pair_of = |row: &tokio_postgres::Row| -> (i32, i32) {
            let (user, other, giver) =
                (row.get("user_id"), row.get("other_id"), row.get("giver_id"));
            (giver, if giver == user { other } else { user })
        };
        let find = |row: &tokio_postgres::Row, production: i64| -> Vec<(i64, Finding)> {
            let pair = pair_of(row);
            let (own, other) = (row.get("own_points"), row.get("other_points"));
            let (sender_points, receiver_points) = if about_taker {
                (other, own)
            } else {
                (own, other)
            };
            let judge = |sums: Sums| {
                let given = sums.given.min(MAX);
                if rule.key == RuleKey::OneSidedTrade {
                    let seen = Trades {
                        trades: sums.times,
                        given_value: given,
                        received_value: sums.received.min(MAX),
                        daily_production_value: production,
                    };
                    return one_sided_trade(rule, seen);
                }
                let seen = Transfers {
                    transports: sums.times,
                    sent_value: given,
                    balance_value: sums.balance.clamp(-MAX, MAX),
                    daily_production_value: production,
                    sender_points,
                    receiver_points,
                };
                if about_taker {
                    alliance_treasury(rule, seen)
                } else {
                    pushing(rule, seen)
                }
            };
            let covered = row.get("covered");
            let exchanges = &history[&pair];
            occasions(
                rule,
                exchanges,
                self.span.from,
                covered,
                balance_hours,
                judge,
            )
        };
        // Most are no breach whatever the production is.
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|row| !find(row, 0).is_empty())
            .collect();
        let mut givers: Vec<i32> = rows.iter().map(|row| pair_of(row).0).collect();
        givers.sort_unstable();
        givers.dedup();
        let income = hourly_income(self.transaction, &givers)
            .await
            .map_err(|error| {
                StaffError::Database(format!("reading the production failed: {error:?}"))
            })?;
        // A bot that trades badly is our own mistake, and nobody gains by what a
        // person gives to one. So trades with a bot are only noted. A note this
        // light never adds up to a case and never counts towards a ban by itself.
        let only_noted = Rule {
            action: RuleAction::Note,
            strong_evidence: false,
            ..rule.clone()
        };
        for row in &rows {
            let (giver, taker) = pair_of(row);
            let with_bot = bots.contains(&giver) || bots.contains(&taker);
            let rule = if with_bot { &only_noted } else { rule };
            // In vacation the mines stand still, which says nothing about the player.
            let production = match income.get(&giver) {
                Some(None) => continue,
                Some(Some(hourly)) => daily_value(*hourly),
                None => 0,
            };
            for (covers_until, mut finding) in find(row, production) {
                if with_bot {
                    finding.severity = 1;
                    finding.evidence["fromBot"] = json!(bots.contains(&giver));
                }
                let about = About {
                    universe_id: row.get("universe_id"),
                    user_id: row.get("user_id"),
                    other_id: Some(row.get("other_id")),
                    covers_until,
                };
                self.record(rule, &about, finding, pass).await?;
            }
        }
        Ok(())
    }

    async fn bots_among(&self, pairs: &[(i32, i32)]) -> Result<BTreeSet<i32>, StaffError> {
        let ids: Vec<i32> = pairs.iter().flat_map(|pair| [pair.0, pair.1]).collect();
        let rows = self
            .transaction
            .query(
                "SELECT id FROM users WHERE id = ANY($1) AND is_bot",
                &[&ids],
            )
            .await?;
        Ok(rows.iter().map(|row| row.get("id")).collect())
    }

    /// Transports that arrived at another player. A trade has its own fleets.
    pub(super) async fn next_transports(&self, batch: &mut Batch) -> Result<Vec<i32>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT DISTINCT LEAST(user_id, target_owner_id) AS low FROM fleets
                 WHERE mission_type = 'transport' AND target_owner_id <> user_id
                   AND LEAST(user_id, target_owner_id) > $1
                   AND arrival_resolved_at > 'epoch'::TIMESTAMPTZ
                       + $2::BIGINT * INTERVAL '1 microsecond'
                   AND arrival_resolved_at <= 'epoch'::TIMESTAMPTZ
                       + $3::BIGINT * INTERVAL '1 microsecond'
                 ORDER BY low LIMIT $4",
                &[&batch.after, &self.span.from, &self.span.until, &batch.size],
            )
            .await?;
        Ok(batch.take(&rows))
    }

    pub(super) async fn transports(
        &self,
        lows: Vec<i32>,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        if self.rule(RuleKey::Pushing).is_none() && self.no_rule_on_detours() {
            return Ok(());
        }
        let rule = self.rules.get(RuleKey::Pushing);
        let [metal, crystal, deuterium] = prices();
        // At least the time the rule itself looks at.
        let hours = rule.param("return_hours").max(i64::from(rule.window_hours));
        let rows = self
            .transaction
            .query(
                "SELECT fleet.user_id, fleet.target_owner_id AS other_id,
                        (EXTRACT(EPOCH FROM fleet.arrival_resolved_at) * 1000000)::BIGINT AS at,
                        LEAST(COALESCE((fleet.result->'delivered'->>'metal')::NUMERIC, 0)
                                * $4::BIGINT
                            + COALESCE((fleet.result->'delivered'->>'crystal')::NUMERIC, 0)
                                * $5::BIGINT
                            + COALESCE((fleet.result->'delivered'->>'deuterium')::NUMERIC, 0)
                                * $6::BIGINT, $7::BIGINT)::BIGINT AS worth
                 FROM fleets AS fleet
                 WHERE fleet.mission_type = 'transport'
                   AND fleet.target_owner_id <> fleet.user_id
                   AND LEAST(fleet.user_id, fleet.target_owner_id) = ANY($1)
                   AND fleet.arrival_resolved_at > 'epoch'::TIMESTAMPTZ
                       + $2::BIGINT * INTERVAL '1 microsecond'
                   AND fleet.arrival_resolved_at <= 'epoch'::TIMESTAMPTZ
                       + $3::BIGINT * INTERVAL '1 microsecond'
                   AND fleet.result ? 'delivered'
                 ORDER BY fleet.arrival_resolved_at, fleet.id",
                &[
                    &lows,
                    &(self.span.from - hours * HOUR),
                    &self.span.until,
                    &metal,
                    &crystal,
                    &deuterium,
                    &MAX,
                ],
            )
            .await?;
        let mut history = History::new();
        for row in &rows {
            let (from, to) = (row.get("user_id"), row.get("other_id"));
            pass_on(&mut history, row.get("at"), from, to, row.get("worth"), 0);
        }
        self.keep_passages(Way::Transport, &history).await?;
        self.judge_pairs(rule, &history, pass).await
    }

    /// The one who loses by the trades of a pair is the one asked about it.
    pub(super) async fn next_trades(&self, batch: &mut Batch) -> Result<Vec<i32>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT DISTINCT LEAST(seller_id, buyer_id) AS low FROM market_listings
                 WHERE accepted_at IS NOT NULL AND LEAST(seller_id, buyer_id) > $1
                   AND accepted_at > 'epoch'::TIMESTAMPTZ
                       + $2::BIGINT * INTERVAL '1 microsecond'
                   AND accepted_at <= 'epoch'::TIMESTAMPTZ
                       + $3::BIGINT * INTERVAL '1 microsecond'
                 ORDER BY low LIMIT $4",
                &[&batch.after, &self.span.from, &self.span.until, &batch.size],
            )
            .await?;
        Ok(batch.take(&rows))
    }

    pub(super) async fn trades(
        &self,
        lows: Vec<i32>,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        if self.rule(RuleKey::OneSidedTrade).is_none() && self.no_rule_on_detours() {
            return Ok(());
        }
        let rule = self.rules.get(RuleKey::OneSidedTrade);
        let [metal, crystal, deuterium] = prices();
        let rows = self
            .transaction
            .query(
                "WITH price (resource, value) AS (
                    VALUES ('metal', $4::BIGINT), ('crystal', $5::BIGINT),
                           ('deuterium', $6::BIGINT)
                 )
                 SELECT listing.seller_id, listing.buyer_id,
                        (EXTRACT(EPOCH FROM listing.accepted_at) * 1000000)::BIGINT AS at,
                        LEAST(listing.offered_amount::NUMERIC * offered.value, $7::BIGINT)::BIGINT
                            AS given,
                        LEAST(listing.wanted_amount::NUMERIC * wanted.value, $7::BIGINT)::BIGINT
                            AS received
                 FROM market_listings AS listing
                 JOIN price AS offered ON offered.resource = listing.offered_resource
                 JOIN price AS wanted ON wanted.resource = listing.wanted_resource
                 WHERE listing.accepted_at IS NOT NULL
                   AND LEAST(listing.seller_id, listing.buyer_id) = ANY($1)
                   AND listing.accepted_at > 'epoch'::TIMESTAMPTZ
                       + $2::BIGINT * INTERVAL '1 microsecond'
                   AND listing.accepted_at <= 'epoch'::TIMESTAMPTZ
                       + $3::BIGINT * INTERVAL '1 microsecond'
                   AND listing.status IN ('under_way', 'completed')
                   AND listing.buyer_id <> listing.seller_id
                 ORDER BY listing.accepted_at, listing.id",
                &[
                    &lows,
                    &(self.span.from - i64::from(rule.window_hours) * HOUR),
                    &self.span.until,
                    &metal,
                    &crystal,
                    &deuterium,
                    &MAX,
                ],
            )
            .await?;
        let mut history = History::new();
        for row in &rows {
            let (seller, buyer) = (row.get("seller_id"), row.get("buyer_id"));
            let (given, received) = (row.get("given"), row.get("received"));
            pass_on(&mut history, row.get("at"), seller, buyer, given, received);
        }
        self.keep_passages(Way::Trade, &history).await?;
        self.judge_pairs(rule, &history, pass).await
    }

    /// Resources that one member paid into the treasury and another one took out.
    pub(super) async fn next_treasuries(&self, batch: &mut Batch) -> Result<Vec<i32>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT DISTINCT alliance_id FROM alliance_treasury_entries
                 WHERE kind IN ('withdrawal', 'payout') AND alliance_id > $1
                   AND created_at > 'epoch'::TIMESTAMPTZ
                       + $2::BIGINT * INTERVAL '1 microsecond'
                   AND created_at <= 'epoch'::TIMESTAMPTZ
                       + $3::BIGINT * INTERVAL '1 microsecond'
                 ORDER BY alliance_id LIMIT $4",
                &[&batch.after, &self.span.from, &self.span.until, &batch.size],
            )
            .await?;
        Ok(batch.take(&rows))
    }

    pub(super) async fn treasuries(
        &self,
        alliances: Vec<i32>,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        if self.rule(RuleKey::AllianceTreasury).is_none() && self.no_rule_on_detours() {
            return Ok(());
        }
        let rule = self.rules.get(RuleKey::AllianceTreasury);
        let known_for = rule
            .param("deposit_hours")
            .max(i64::from(rule.window_hours));
        let rows = self
            .transaction
            .query(
                "SELECT entry.alliance_id, entry.user_id, entry.kind,
                        entry.metal, entry.crystal, entry.deuterium,
                        entry.metal_after, entry.crystal_after, entry.deuterium_after,
                        (EXTRACT(EPOCH FROM entry.created_at) * 1000000)::BIGINT AS at
                 FROM alliance_treasury_entries AS entry
                 WHERE entry.alliance_id = ANY($1)
                   AND entry.created_at > 'epoch'::TIMESTAMPTZ
                       + $2::BIGINT * INTERVAL '1 microsecond'
                   AND entry.created_at <= 'epoch'::TIMESTAMPTZ
                       + $3::BIGINT * INTERVAL '1 microsecond'
                 ORDER BY entry.alliance_id, entry.id",
                &[
                    &alliances,
                    &(self.span.from - known_for * HOUR),
                    &self.span.until,
                ],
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
        let mut history = History::new();
        for ledger in ledgers.values() {
            for passage in passages(ledger, prices()) {
                let value = passage.value.min(MAX);
                pass_on(&mut history, passage.at, passage.from, passage.to, value, 0);
            }
        }
        for exchanges in history.values_mut() {
            exchanges.sort_by_key(|exchange| exchange.at);
        }
        self.keep_passages(Way::Treasury, &history).await?;
        self.judge_pairs(rule, &history, pass).await
    }

    /// ANT-002, ANT-007, ANT-008. One finding for a pair, about the younger account.
    /// On a network with many accounts nothing is said about pairs.
    pub(super) async fn accesses(
        &self,
        accounts: Vec<i32>,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let Some(rule) = self.rule(RuleKey::SharedAccess) else {
            return Ok(());
        };
        let transaction = self.transaction;
        // Keeps which networks and browsers were used. A session only knows the
        // latest one. Who was there on another day already is known already.
        let mut newly_seen: Vec<i32> = transaction
        .query(
            "INSERT INTO antiabuse_access (user_id, universe_id, day, network_digest, device_digest)
             SELECT DISTINCT player.id, player.universe_id,
                    (session.last_used_at AT TIME ZONE 'UTC')::DATE, session.ip_digest,
                    COALESCE(session.user_agent_digest, ''::BYTEA)
             FROM auth_sessions AS session
             JOIN users AS player ON player.id = session.user_id
             WHERE session.user_id = ANY($1)
               AND session.last_used_at > 'epoch'::TIMESTAMPTZ
                   + $2::BIGINT * INTERVAL '1 microsecond'
               AND session.ip_digest IS NOT NULL
               AND player.universe_id IS NOT NULL AND player.privacy_erased_at IS NULL
               AND NOT player.privacy_erasure_pending AND NOT player.privacy_restriction_active
             ON CONFLICT DO NOTHING RETURNING user_id",
            &[&accounts, &self.span.from],
        )
        .await?
        .iter()
        .map(|row| row.get("user_id"))
        .collect();
        newly_seen.sort_unstable();
        newly_seen.dedup();
        if newly_seen.is_empty() {
            return Ok(());
        }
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
                    WHERE network.accounts <= $5 AND older.user_id < younger.user_id
                      AND (older.user_id = ANY($3) OR younger.user_id = ANY($3))
                    GROUP BY younger.user_id, older.user_id, younger.universe_id
                    HAVING COUNT(DISTINCT younger.day) >= $4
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
                    &newly_seen,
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
                 WHERE network.accounts > $5 AND player.id = ANY($3) AND {ACCUSABLE}
                   AND NOT EXISTS (
                       SELECT 1 FROM antiabuse_findings AS earlier
                       WHERE earlier.rule_key = $1 AND earlier.user_id = player.id
                         AND earlier.other_id IS NULL
                         AND earlier.covers_until > now() - make_interval(hours => $2)
                   )
                 GROUP BY player.id
                 HAVING COUNT(DISTINCT seen.day) >= $4
                 ORDER BY player.id"
                ),
                &[
                    &rule.key.as_str(),
                    &rule.window_hours,
                    &newly_seen,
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
                    covers_until: self.span.until,
                };
                self.record(rule, &about, finding, pass).await?;
            }
        }
        Ok(())
    }

    /// Fleets, research, and orders to shipyards when they were given. A building
    /// may have waited in the queue and started by itself, and the fleets of a
    /// trade leave when somebody else accepts it, so neither says when the player
    /// was there.
    pub(super) async fn rhythms(
        &self,
        accounts: Vec<i32>,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let Some(rule) = self.rule(RuleKey::Automation) else {
            return Ok(());
        };
        let rows = self
            .transaction
            .query(
                &format!(
                    "WITH bounds AS (
                        SELECT 'epoch'::TIMESTAMPTZ + $3::BIGINT * INTERVAL '1 microsecond'
                                   AS new_since,
                               'epoch'::TIMESTAMPTZ + $4::BIGINT * INTERVAL '1 microsecond'
                                   AS until,
                               'epoch'::TIMESTAMPTZ + $4::BIGINT * INTERVAL '1 microsecond'
                                   - make_interval(hours => $5) AS since
                     ), watched AS (
                        SELECT player.id, player.universe_id, dealt.note, dealt.case_until,
                               dealt.beyond_a_person
                        FROM users AS player
                        CROSS JOIN bounds
                        CROSS JOIN LATERAL {DEALT} AS dealt
                        WHERE player.id = ANY($2) AND {ACCUSABLE}
                          AND (EXISTS (SELECT 1 FROM fleets WHERE user_id = player.id
                                         AND departed_at > new_since AND departed_at <= until)
                            OR EXISTS (SELECT 1 FROM research_queue WHERE user_id = player.id
                                         AND start_time > new_since AT TIME ZONE 'UTC'
                                         AND start_time <= until AT TIME ZONE 'UTC')
                            OR EXISTS (SELECT 1 FROM planets JOIN shipyard_queue AS queue
                                         ON queue.planet_id = planets.id
                                       WHERE planets.user_id = player.id
                                         AND ordered_at > new_since AND ordered_at <= until)
                            OR EXISTS (SELECT 1 FROM moons JOIN shipyard_queue AS queue
                                         ON queue.moon_id = moons.id
                                       WHERE moons.user_id = player.id
                                         AND ordered_at > new_since AND ordered_at <= until))
                     )
                     SELECT watched.id AS user_id, watched.universe_id, watched.note,
                            watched.case_until, watched.beyond_a_person, actions.times,
                            actions.launches
                     FROM watched CROSS JOIN bounds
                     CROSS JOIN LATERAL (
                        SELECT COALESCE(array_agg(DISTINCT action.at ORDER BY action.at)
                                   FILTER (WHERE NOT action.is_launch), '{{}}') AS times,
                               COALESCE(array_agg(DISTINCT action.at ORDER BY action.at)
                                   FILTER (WHERE action.is_launch), '{{}}') AS launches
                        FROM (
                            SELECT EXTRACT(EPOCH FROM departed_at)::BIGINT AS at,
                                   TRUE AS is_launch
                            FROM fleets
                            WHERE user_id = watched.id AND mission_type <> 'trade'
                              AND departed_at > since AND departed_at <= until
                              AND NOT sent_by_assistant(user_id, command_id)
                            UNION
                            SELECT EXTRACT(EPOCH FROM start_time)::BIGINT, FALSE
                            FROM research_queue
                            WHERE user_id = watched.id
                              AND start_time > since AT TIME ZONE 'UTC'
                              AND start_time <= until AT TIME ZONE 'UTC'
                            UNION
                            SELECT EXTRACT(EPOCH FROM queue.ordered_at)::BIGINT, FALSE
                            FROM planets JOIN shipyard_queue AS queue
                              ON queue.planet_id = planets.id
                            WHERE planets.user_id = watched.id AND queue.moon_id IS NULL
                              AND ordered_at > since AND ordered_at <= until
                            UNION
                            SELECT EXTRACT(EPOCH FROM queue.ordered_at)::BIGINT, FALSE
                            FROM moons JOIN shipyard_queue AS queue ON queue.moon_id = moons.id
                            WHERE moons.user_id = watched.id
                              AND ordered_at > since AND ordered_at <= until
                        ) AS action
                        WHERE action.at > watched.beyond_a_person
                     ) AS actions
                     WHERE cardinality(actions.times) + cardinality(actions.launches) >= $6 ORDER BY watched.id"
                ),
                &[
                    &rule.key.as_str(),
                    &accounts,
                    &self.span.from,
                    &self.span.until,
                    &rule.window_hours,
                    &(rule.param("min_actions") as i32),
                ],
            )
            .await?;
        for row in rows {
            let (others, launches): (Vec<i64>, Vec<i64>) = (row.get("times"), row.get("launches"));
            let times = in_order(&others, &launches);
            let dealt = Dealt {
                note: row.get("note"),
                case: row.get("case_until"),
                beyond_a_person: row.get("beyond_a_person"),
            };
            if automation(rule, &times, dealt).is_none() {
                continue;
            }
            // Few players are left here, so only now it is worth asking.
            let calls = self.agent_calls(row.get("user_id"), &others).await?;
            let own = in_order(&without_agents(&others, &calls), &launches);
            if let Some(finding) = automation(rule, &own, dealt) {
                let about = About {
                    universe_id: row.get("universe_id"),
                    user_id: row.get("user_id"),
                    other_id: None,
                    covers_until: self.span.until,
                };
                self.record(rule, &about, finding, pass).await?;
            }
        }
        Ok(())
    }

    /// First and last second of the calls that agents of the player made and the
    /// policy for MCP allowed (MCP-022). Reading orders nothing.
    pub(super) async fn agent_calls(
        &self,
        user_id: i32,
        times: &[i64],
    ) -> Result<Vec<(i64, i64)>, StaffError> {
        let (Some(first), Some(last)) = (times.first(), times.last()) else {
            return Ok(Vec::new());
        };
        let rows = self
            .transaction
            .query(
                "SELECT FLOOR(EXTRACT(EPOCH FROM occurred_at))::BIGINT AS first,
                        CEIL(EXTRACT(EPOCH FROM occurred_at)
                             + COALESCE(duration_ms, 60000) / 1000.0)::BIGINT AS last
                 FROM mcp_calls
                 WHERE user_id = $1 AND server = 'player' AND decision = 'allow'
                   AND tool !~ '^(get|list|search|read)_'
                   AND occurred_at >= to_timestamp($2::BIGINT) - INTERVAL '1 minute'
                   AND occurred_at <= to_timestamp($3::BIGINT) + INTERVAL '1 second'
                 ORDER BY occurred_at, id",
                &[&user_id, first, last],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| (row.get("first"), row.get("last")))
            .collect())
    }
}

pub(super) fn in_order(some: &[i64], others: &[i64]) -> Vec<i64> {
    let mut all = [some, others].concat();
    all.sort_unstable();
    all.dedup();
    all
}

pub(super) fn daily_value(hourly: [i64; 3]) -> i64 {
    hourly
        .iter()
        .zip(prices())
        .map(|(rate, price)| (*rate).max(0).saturating_mul(24 * price))
        .fold(0, i64::saturating_add)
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
        (
            "banReleasedBy",
            json!(row.get::<_, Option<i32>>("ban_released_by")),
        ),
        ("otherId", json!(row.get::<_, Option<i32>>("other_id"))),
        ("foundAtUnix", json!(row.get::<_, i64>("found_at_unix"))),
        ("evidence", row.get("evidence")),
    ]))
}
