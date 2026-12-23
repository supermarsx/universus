//! What goes from one account to another besides plain gifts, and programs that
//! hide. The stages before `battles` keep what they read as passages; the rules
//! look at those only. All of this makes notes and cases, never a ban.

use std::collections::{BTreeMap, BTreeSet};

use game_antiabuse::{
    agreement, arranged, beyond_the_own_part, fed, feeders, hidden_automation, in_step,
    look_at_chain, look_at_pair, passed_through, without_agents, Battle, Feeder, Finding, Gift,
    JointFleet, Launch, Pair, Playing, RequestDay, Rule, RuleKey, Side, Way, PASSED_ON_WITHIN,
};
use serde_json::{json, Value};

use super::scan::{daily_value, in_order, prices, About, Accused, Batch, History, Look, HOUR, MAX};
use super::AntiabusePass;
use crate::gameplay::settle::hourly_income;
use crate::StaffError;

const PAIR_RULES: [RuleKey; 3] = [
    RuleKey::ArrangedBattles,
    RuleKey::JointAttacks,
    RuleKey::Detours,
];
/// An order this short before the impact does not show that somebody could still
/// have sent the fleet away.
const TOO_LATE_SECONDS: i32 = 300;
/// How many other accounts are compared with one.
const COMPARED: i64 = 30;
const DAY: i64 = 86_400;

struct Passage {
    way: Way,
    gift: Gift,
}

/// What is known about one battle.
struct Fought {
    at: i64,
    attacker: i32,
    defender: i32,
    figures: Battle,
    /// Of the attacking side.
    fleets: Vec<JointFleet>,
}

/// Player, launches and other actions in seconds.
type Actions = BTreeMap<i32, Vec<i64>>;

fn worth(units: &Value) -> i64 {
    let Some(units) = units.as_object() else {
        return 0;
    };
    units
        .iter()
        .filter_map(|(name, count)| {
            let cost = game_economy::unit_spec(name).ok()?.cost;
            let value = [cost.metal, cost.crystal, cost.deuterium]
                .into_iter()
                .zip(prices())
                .fold(0_i64, |sum, (amount, price)| {
                    sum.saturating_add(amount.saturating_mul(price))
                });
            Some(value.saturating_mul(count.as_i64()?.max(0)))
        })
        .fold(0, i64::saturating_add)
        .min(MAX)
}

fn worth_of(amounts: [i64; 3]) -> i64 {
    amounts
        .into_iter()
        .zip(prices())
        .fold(0_i64, |sum, (amount, price)| {
            sum.saturating_add(amount.max(0).saturating_mul(price))
        })
        .min(MAX)
}

impl Look<'_> {
    pub(super) fn no_rule_on_detours(&self) -> bool {
        PAIR_RULES.iter().all(|key| self.rule(*key).is_none())
    }

    /// Keeps what one of two lost to the other by each exchange in the span.
    pub(super) async fn keep_passages(
        &self,
        way: Way,
        history: &History,
    ) -> Result<(), StaffError> {
        let mut passages = Vec::new();
        for ((from, to), exchanges) in history {
            for exchange in exchanges.iter().filter(|one| one.at > self.span.from) {
                passages.push(Passage {
                    way,
                    gift: Gift {
                        at: exchange.at,
                        from: *from,
                        to: *to,
                        value: exchange.given.saturating_sub(exchange.received),
                        battle: 0,
                    },
                });
            }
        }
        self.store(&passages).await
    }

    async fn store(&self, passages: &[Passage]) -> Result<(), StaffError> {
        // One transaction may resolve several flights at the same moment.
        let mut sums: BTreeMap<(i32, i32, &str, i64, i64), i64> = BTreeMap::new();
        for Passage { way, gift } in passages {
            if gift.from != gift.to {
                let sum = sums
                    .entry((gift.from, gift.to, way.as_str(), gift.at, gift.battle))
                    .or_default();
                *sum = sum.saturating_add(gift.value).min(MAX);
            }
        }
        sums.retain(|_, value| *value > 0);
        if sums.is_empty() || self.no_rule_on_detours() {
            return Ok(());
        }
        let (mut from, mut to, mut ways) = (Vec::new(), Vec::new(), Vec::new());
        let (mut at, mut battles, mut values) = (Vec::new(), Vec::new(), Vec::new());
        for ((giver, taker, way, moment, battle), value) in sums {
            from.push(giver);
            to.push(taker);
            ways.push(way);
            at.push(moment);
            battles.push(battle);
            values.push(value);
        }
        self.transaction
            .execute(
                "INSERT INTO antiabuse_passages (from_id, to_id, way, at, battle_id, value)
                 SELECT passed.from_id, passed.to_id, passed.way,
                        'epoch'::TIMESTAMPTZ + passed.at * INTERVAL '1 microsecond',
                        passed.battle_id, passed.value
                 FROM UNNEST($1::INTEGER[], $2::INTEGER[], $3::TEXT[], $4::BIGINT[], $5::BIGINT[],
                             $6::BIGINT[]) AS passed (from_id, to_id, way, at, battle_id, value)
                 JOIN users AS giver ON giver.id = passed.from_id
                 JOIN users AS taker ON taker.id = passed.to_id
                 WHERE NOT giver.is_bot AND NOT taker.is_bot
                   AND giver.privacy_erased_at IS NULL AND taker.privacy_erased_at IS NULL
                   AND NOT giver.privacy_erasure_pending AND NOT taker.privacy_erasure_pending
                   AND NOT giver.privacy_restriction_active AND NOT taker.privacy_restriction_active
                 ON CONFLICT DO NOTHING",
                &[&from, &to, &ways, &at, &battles, &values],
            )
            .await?;
        Ok(())
    }

    /// Battles in which these accounts were attacked, debris that they collected,
    /// and fuel that they gave from a depot.
    pub(super) async fn battles(&self, batch: &mut Batch) -> Result<(), StaffError> {
        let accounts = self.next_accounts(batch).await?;
        if accounts.is_empty() || self.no_rule_on_detours() {
            return Ok(());
        }
        let mut passages = self.depot_supplies(&accounts).await?;
        let rows = self
            .transaction
            .query(
                "SELECT id FROM combat_reports
                 WHERE defender_id = ANY($1)
                   AND fought_at > 'epoch'::TIMESTAMPTZ + $2::BIGINT * INTERVAL '1 microsecond'
                   AND fought_at <= 'epoch'::TIMESTAMPTZ + $3::BIGINT * INTERVAL '1 microsecond'",
                &[&accounts, &self.span.from, &self.span.until],
            )
            .await?;
        let reports: Vec<i32> = rows.iter().map(|row| row.get("id")).collect();
        for (id, battle) in self.fought(&reports).await? {
            let mut keep = |way, from, to, value| {
                let gift = Gift {
                    at: battle.at,
                    from,
                    to,
                    value,
                    battle: i64::from(id),
                };
                passages.push(Passage { way, gift });
            };
            if arranged(&battle.figures) == Some(Way::LeftToBeTaken) {
                for fleet in &battle.fleets {
                    let way = Way::LeftToBeTaken;
                    keep(way, battle.defender, fleet.player, fleet.loot);
                }
            }
            for (from, to, value) in beyond_the_own_part(&battle.fleets) {
                keep(Way::JointAttack, from, to, value);
            }
        }
        passages.extend(self.collected_debris(&accounts).await?);
        self.store(&passages).await
    }

    async fn depot_supplies(&self, accounts: &[i32]) -> Result<Vec<Passage>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT host_user_id, guest_user_id, deuterium,
                        (EXTRACT(EPOCH FROM supplied_at) * 1000000)::BIGINT AS at
                 FROM alliance_depot_supplies
                 WHERE host_user_id = ANY($1)
                   AND supplied_at > 'epoch'::TIMESTAMPTZ + $2::BIGINT * INTERVAL '1 microsecond'
                   AND supplied_at <= 'epoch'::TIMESTAMPTZ + $3::BIGINT * INTERVAL '1 microsecond'",
                &[&accounts, &self.span.from, &self.span.until],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| Passage {
                way: Way::Depot,
                gift: Gift {
                    at: row.get("at"),
                    from: row.get("host_user_id"),
                    to: row.get("guest_user_id"),
                    value: worth_of([0, 0, row.get("deuterium")]),
                    battle: 0,
                },
            })
            .collect())
    }

    async fn fought(&self, reports: &[i32]) -> Result<BTreeMap<i32, Fought>, StaffError> {
        let mut battles = BTreeMap::new();
        if reports.is_empty() {
            return Ok(battles);
        }
        let rows = self
            .transaction
            .query(
                "SELECT report.id, report.attacker_id, report.defender_id,
                        (EXTRACT(EPOCH FROM report.fought_at) * 1000000)::BIGINT AS at,
                        COALESCE(EXTRACT(EPOCH FROM report.fought_at - leader.departed_at), 0)::BIGINT
                            AS warning,
                        COALESCE(leader.departed_at IS NOT NULL AND (
                            EXISTS (SELECT 1 FROM fleets
                                    WHERE user_id = report.defender_id AND mission_type <> 'trade'
                                      AND departed_at > leader.departed_at
                                      AND departed_at < last_chance.at AND NOT sent_by_assistant(user_id, command_id))
                            OR EXISTS (SELECT 1 FROM planets JOIN shipyard_queue AS queue
                                         ON queue.planet_id = planets.id
                                       WHERE planets.user_id = report.defender_id
                                         AND queue.ordered_at > leader.departed_at
                                         AND queue.ordered_at < last_chance.at)
                            OR EXISTS (SELECT 1 FROM research_queue
                                       WHERE user_id = report.defender_id
                                         AND start_time > leader.departed_at AT TIME ZONE 'UTC'
                                         AND start_time < last_chance.at AT TIME ZONE 'UTC')
                        ), FALSE) AS was_there
                     FROM combat_reports AS report
                     LEFT JOIN fleets AS leader ON leader.id = report.fleet_id
                     CROSS JOIN LATERAL (
                        SELECT report.fought_at - make_interval(secs => $2::INTEGER) AS at
                     ) AS last_chance
                     WHERE report.id = ANY($1) AND report.attacker_id <> report.defender_id",
                &[&reports, &TOO_LATE_SECONDS],
            )
            .await?;
        for row in &rows {
            let battle = Fought {
                at: row.get("at"),
                attacker: row.get("attacker_id"),
                defender: row.get("defender_id"),
                figures: Battle {
                    warning: row.get("warning"),
                    defender_was_there: row.get("was_there"),
                    ..Battle::default()
                },
                fleets: Vec::new(),
            };
            battles.insert(row.get("id"), battle);
        }
        let rows = self
            .transaction
            .query(
                "SELECT report_id, side, user_id, forces, losses, rebuilt,
                        loot_metal, loot_crystal, loot_deuterium
                 FROM combat_report_participants WHERE report_id = ANY($1)
                 ORDER BY report_id, side, slot",
                &[&reports],
            )
            .await?;
        for row in &rows {
            let Some(battle) = battles.get_mut(&row.get::<_, i32>("report_id")) else {
                continue;
            };
            let had = worth(&row.get("forces"));
            let lost = (worth(&row.get("losses")) - worth(&row.get("rebuilt"))).max(0);
            let figures = &mut battle.figures;
            if row.get::<_, &str>("side") == "attacker" {
                figures.attacker_had = figures.attacker_had.saturating_add(had);
                figures.attacker_lost = figures.attacker_lost.saturating_add(lost);
                let loot = ["loot_metal", "loot_crystal", "loot_deuterium"];
                battle.fleets.push(JointFleet {
                    player: row.get("user_id"),
                    force: had,
                    loot: worth_of(loot.map(|name| row.get(name))),
                });
            } else {
                figures.defender_had = figures.defender_had.saturating_add(had);
                figures.defender_lost = figures.defender_lost.saturating_add(lost);
            }
        }
        Ok(battles)
    }

    /// Debris belongs to the last battle at the place in the three days before.
    async fn collected_debris(&self, accounts: &[i32]) -> Result<Vec<Passage>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT harvest.user_id, battle.id AS report_id,
                        (EXTRACT(EPOCH FROM harvest.arrival_resolved_at) * 1000000)::BIGINT AS at,
                        COALESCE((harvest.result->'collected'->>'metal')::BIGINT, 0) AS metal,
                        COALESCE((harvest.result->'collected'->>'crystal')::BIGINT, 0) AS crystal,
                        COALESCE((harvest.result->'collected'->>'deuterium')::BIGINT, 0)
                            AS deuterium,
                        EXISTS (
                            SELECT 1 FROM combat_report_participants AS fighter
                            JOIN fleets AS other ON other.user_id = fighter.user_id
                            WHERE fighter.report_id = battle.id AND other.mission_type = 'harvest'
                              AND other.universe_id = harvest.universe_id
                              AND other.target_galaxy = harvest.target_galaxy
                              AND other.target_system = harvest.target_system
                              AND other.target_position = harvest.target_position
                              AND other.arrival_resolved_at >= battle.fought_at
                              AND other.arrival_resolved_at <= harvest.arrival_resolved_at
                        ) AS fighters_came
                 FROM fleets AS harvest
                 CROSS JOIN LATERAL (
                    SELECT id, fought_at FROM combat_reports
                    WHERE universe_id = harvest.universe_id
                      AND planet_galaxy = harvest.target_galaxy
                      AND planet_system = harvest.target_system
                      AND planet_position = harvest.target_position
                      AND fought_at <= harvest.arrival_resolved_at
                      AND fought_at > harvest.arrival_resolved_at - INTERVAL '3 days'
                    ORDER BY fought_at DESC, id DESC LIMIT 1
                 ) AS battle
                 WHERE harvest.mission_type = 'harvest' AND harvest.user_id = ANY($1)
                   AND harvest.arrival_resolved_at > 'epoch'::TIMESTAMPTZ
                       + $2::BIGINT * INTERVAL '1 microsecond'
                   AND harvest.arrival_resolved_at <= 'epoch'::TIMESTAMPTZ
                       + $3::BIGINT * INTERVAL '1 microsecond'",
                &[&accounts, &self.span.from, &self.span.until],
            )
            .await?;
        let mut reports: Vec<i32> = rows.iter().map(|row| row.get("report_id")).collect();
        reports.sort_unstable();
        reports.dedup();
        let battles = self.fought(&reports).await?;
        let mut passages = Vec::new();
        for row in &rows {
            let (report, collector): (i32, i32) = (row.get("report_id"), row.get("user_id"));
            let Some(battle) = battles.get(&report) else {
                continue;
            };
            let look = arranged(&battle.figures);
            let attacked = battle.fleets.iter().any(|one| one.player == collector);
            let (way, from) = if collector == battle.defender {
                if look != Some(Way::HopelessAttack) {
                    continue;
                }
                (Way::HopelessAttack, battle.attacker)
            } else if attacked {
                if look != Some(Way::LeftToBeTaken) {
                    continue;
                }
                (Way::LeftToBeTaken, battle.defender)
            } else if row.get("fighters_came") {
                continue;
            } else if battle.figures.attacker_lost > battle.figures.defender_lost {
                (Way::DebrisLeft, battle.attacker)
            } else {
                // Whoever was raided left nothing to anybody.
                continue;
            };
            passages.push(Passage {
                way,
                gift: Gift {
                    at: row.get("at"),
                    from,
                    to: collector,
                    value: worth_of(["metal", "crystal", "deuterium"].map(|name| row.get(name))),
                    battle: i64::from(report),
                },
            });
        }
        Ok(passages)
    }

    async fn passages_of(
        &self,
        givers: &[i32],
        takers: &[i32],
        since: i64,
    ) -> Result<Vec<(Way, Gift)>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT from_id, to_id, way, value, battle_id,
                        (EXTRACT(EPOCH FROM at) * 1000000)::BIGINT AS moment
                 FROM (
                    SELECT * FROM antiabuse_passages WHERE from_id = ANY($1)
                      AND at > 'epoch'::TIMESTAMPTZ + $3::BIGINT * INTERVAL '1 microsecond'
                    UNION
                    SELECT * FROM antiabuse_passages WHERE to_id = ANY($2)
                      AND at > 'epoch'::TIMESTAMPTZ + $3::BIGINT * INTERVAL '1 microsecond'
                 ) AS passed
                 WHERE at <= 'epoch'::TIMESTAMPTZ + $4::BIGINT * INTERVAL '1 microsecond'
                 ORDER BY at, from_id, to_id, way, battle_id",
                &[&givers, &takers, &since, &self.span.until],
            )
            .await?;
        rows.iter()
            .map(|row| {
                let name: &str = row.get("way");
                let way = Way::parse(name)
                    .ok_or_else(|| StaffError::Database(format!("unknown way {name}")))?;
                let gift = Gift {
                    at: row.get("moment"),
                    from: row.get("from_id"),
                    to: row.get("to_id"),
                    value: row.get("value"),
                    battle: row.get("battle_id"),
                };
                Ok((way, gift))
            })
            .collect()
    }

    /// What passed between two accounts, through one of these accounts, and from
    /// several accounts to one of them.
    pub(super) async fn detours(
        &self,
        batch: &mut Batch,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let accounts = self.next_accounts(batch).await?;
        if self.no_rule_on_detours() {
            return Ok(());
        }
        let active: Vec<i32> = self
            .transaction
            .query(
                "SELECT account.id FROM UNNEST($1::INTEGER[]) AS account (id)
                 WHERE EXISTS (SELECT 1 FROM antiabuse_passages WHERE from_id = account.id
                        AND at > 'epoch'::TIMESTAMPTZ + $2::BIGINT * INTERVAL '1 microsecond')
                    OR EXISTS (SELECT 1 FROM antiabuse_passages WHERE to_id = account.id
                        AND at > 'epoch'::TIMESTAMPTZ + $2::BIGINT * INTERVAL '1 microsecond')",
                &[&accounts, &self.span.from],
            )
            .await?
            .iter()
            .map(|row| row.get("id"))
            .collect();
        if active.is_empty() {
            return Ok(());
        }
        let hours = PAIR_RULES
            .iter()
            .map(|key| i64::from(self.rules.get(*key).window_hours))
            .max()
            .unwrap_or_default();
        let since = self.span.from - hours * HOUR - PASSED_ON_WITHIN;
        let near = self.passages_of(&active, &active, since).await?;
        let mut givers: BTreeSet<i32> = near.iter().map(|(_, gift)| gift.from).collect();
        givers.extend(&active);
        let givers: Vec<i32> = givers.into_iter().collect();
        // What the neighbours gave to others, and what they got from these.
        let all = self.passages_of(&givers, &active, since).await?;
        let mut play = Passed::sorted(all);
        let people: Vec<i32> = play.around.keys().copied().collect();
        play.production = self.production(&people).await?;
        play.points = self.points(&people).await?;

        for key in PAIR_RULES {
            if let Some(rule) = self.rule(key) {
                for side in Side::ALL {
                    self.look_at_pairs(rule, side, &active, &play, pass).await?;
                }
            }
        }
        if let Some(rule) = self.rule(RuleKey::Detours) {
            self.look_at_chains(rule, &active, &play, pass).await?;
            self.look_at_feeders(rule, &active, &play, pass).await?;
        }
        Ok(())
    }

    /// Those of the pairs of which the rule may accuse this side, with what is known
    /// about them.
    async fn known_pairs(
        &self,
        rule: &Rule,
        side: Side,
        pairs: &[(i32, i32)],
        play: &Passed,
    ) -> Result<Vec<KnownPair>, StaffError> {
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let about: Vec<(i32, Option<i32>)> = pairs
            .iter()
            .map(|(from, to)| match side {
                Side::Giver => (*from, Some(*to)),
                Side::Taker => (*to, Some(*from)),
            })
            .collect();
        let accused = self.accused(rule, &about).await?;
        let connected = self.connected(pairs).await?;
        let dealt = |from: i32, to: i32| {
            let gifts = play.pairs.get(&(from, to));
            gifts.is_some_and(|all| all.iter().any(|(way, _)| !way.is_battle()))
        };
        Ok(accused
            .into_iter()
            .filter_map(|accused| {
                let (from, to) = match side {
                    Side::Giver => (accused.user_id, accused.other_id?),
                    Side::Taker => (accused.other_id?, accused.user_id),
                };
                let pair = Pair {
                    know_each_other: connected.contains(&(from, to))
                        || dealt(from, to)
                        || dealt(to, from),
                    ..play.pair(from, to)?
                };
                Some(KnownPair {
                    accused,
                    ends: (from, to),
                    pair,
                })
            })
            .collect())
    }

    /// Pairs in one alliance or on one network.
    async fn connected(&self, pairs: &[(i32, i32)]) -> Result<BTreeSet<(i32, i32)>, StaffError> {
        let (from, to): (Vec<i32>, Vec<i32>) = pairs.iter().copied().unzip();
        let rows = self
            .transaction
            .query(
                "SELECT pair.from_id, pair.to_id
                 FROM UNNEST($1::INTEGER[], $2::INTEGER[]) AS pair (from_id, to_id)
                 WHERE EXISTS (SELECT 1 FROM alliance_members AS mine
                               JOIN alliance_members AS theirs USING (alliance_id)
                               WHERE mine.user_id = pair.from_id AND theirs.user_id = pair.to_id)
                    OR EXISTS (SELECT 1 FROM antiabuse_access AS mine
                               JOIN antiabuse_access AS theirs USING (network_digest, day)
                               WHERE mine.user_id = pair.from_id AND theirs.user_id = pair.to_id)",
                &[&from, &to],
            )
            .await?;
        Ok(rows.iter().map(|row| (row.get(0), row.get(1))).collect())
    }

    /// `None` in vacation.
    async fn production(&self, players: &[i32]) -> Result<BTreeMap<i32, Option<i64>>, StaffError> {
        let income = hourly_income(self.transaction, players)
            .await
            .map_err(|error| {
                StaffError::Database(format!("reading the production failed: {error:?}"))
            })?;
        Ok(players
            .iter()
            .map(|player| {
                let daily = match income.get(player) {
                    Some(hourly) => hourly.map(daily_value),
                    None => Some(0),
                };
                (*player, daily)
            })
            .collect())
    }

    async fn look_at_pairs(
        &self,
        rule: &Rule,
        side: Side,
        active: &[i32],
        play: &Passed,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let none = Vec::new();
        let look = |from: i32, to: i32, pair: Pair, covered: Option<i64>| {
            let given = play.pairs.get(&(from, to)).unwrap_or(&none);
            let returned: Vec<Gift> = play
                .pairs
                .get(&(to, from))
                .unwrap_or(&none)
                .iter()
                .map(|(_, gift)| *gift)
                .collect();
            look_at_pair(rule, side, given, &returned, pair, self.span.from, covered)
        };
        // Most are no breach, so the database is asked about few.
        let pairs: Vec<(i32, i32)> = play
            .pairs
            .keys()
            .filter(|(from, to)| {
                let accused = match side {
                    Side::Giver => from,
                    Side::Taker => to,
                };
                active.binary_search(accused).is_ok()
                    && play
                        .pair(*from, *to)
                        .is_some_and(|pair| !look(*from, *to, pair, None).is_empty())
            })
            .copied()
            .collect();
        for known in self.known_pairs(rule, side, &pairs, play).await? {
            let (from, to) = known.ends;
            for (at, finding) in look(from, to, known.pair, known.accused.covered) {
                self.record(rule, &known.about(at), finding, pass).await?;
            }
        }
        Ok(())
    }

    async fn look_at_chains(
        &self,
        rule: &Rule,
        active: &[i32],
        play: &Passed,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let nobody = Vec::new();
        let look = |middle: i32, passed: &[Gift], (from, to): (i32, i32), pair, covered| {
            let around = play.around.get(&from).unwrap_or(&nobody).iter();
            let given: Vec<Gift> = around.filter(|gift| gift.from == from).copied().collect();
            debug_assert!(passed.iter().all(|gift| (gift.from, gift.to) == (from, to)));
            look_at_chain(rule, middle, passed, &given, pair, self.span.from, covered)
        };
        let mut suspicious: BTreeMap<(i32, i32), Vec<Through>> = BTreeMap::new();
        for middle in active {
            let around = play.around.get(middle).unwrap_or(&nobody);
            let mut chains: BTreeMap<(i32, i32), Vec<Gift>> = BTreeMap::new();
            for gift in passed_through(*middle, around) {
                chains.entry((gift.from, gift.to)).or_default().push(gift);
            }
            for (ends, passed) in chains {
                let is_much = play
                    .pair(ends.0, ends.1)
                    .is_some_and(|pair| !look(*middle, &passed, ends, pair, None).is_empty());
                if is_much {
                    let through = suspicious.entry(ends).or_default();
                    through.push((*middle, passed));
                }
            }
        }
        let pairs: Vec<(i32, i32)> = suspicious.keys().copied().collect();
        for known in self.known_pairs(rule, Side::Giver, &pairs, play).await? {
            for (middle, passed) in &suspicious[&known.ends] {
                let covered = known.accused.covered;
                for (at, finding) in look(*middle, passed, known.ends, known.pair, covered) {
                    self.record(rule, &known.about(at), finding, pass).await?;
                }
            }
        }
        Ok(())
    }

    async fn look_at_feeders(
        &self,
        rule: &Rule,
        active: &[i32],
        play: &Passed,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let nobody = Vec::new();
        let givers_of = |player: i32| -> Vec<i32> {
            let around = play.around.get(&player).unwrap_or(&nobody).iter();
            let mut givers: Vec<i32> = around
                .filter(|gift| gift.to == player)
                .map(|gift| gift.from)
                .collect();
            givers.sort_unstable();
            givers.dedup();
            givers
        };
        let until = self.span.until;
        let look = |player: i32, covered: Option<i64>| {
            let window = i64::from(rule.window_hours) * HOUR;
            let since = (until - window).max(covered.unwrap_or(0));
            let givers = givers_of(player);
            if (givers.len() as i64) < rule.param("min_feeders") {
                return None;
            }
            let look = fed(player, &givers, since, until, |one| {
                play.around.get(&one).cloned().unwrap_or_default()
            });
            let production = |one: i32| play.production.get(&one).copied().flatten();
            let points = |one: i32| play.points.get(&one).copied().unwrap_or_default();
            let givers: Vec<Feeder> = look
                .givers
                .iter()
                .filter_map(|giver| {
                    Some(Feeder {
                        player: giver.player,
                        value: giver.value,
                        given_in_all: giver.given_in_all,
                        days: giver.days,
                        daily_production_value: production(giver.player)?,
                        points: points(giver.player),
                    })
                })
                .collect();
            let (own, kept) = (production(player)?, look.kept_percent);
            feeders(rule, points(player), own, kept, &givers)
        };
        let about: Vec<(i32, Option<i32>)> = active
            .iter()
            .filter(|player| look(**player, None).is_some())
            .map(|player| (*player, None))
            .collect();
        if about.is_empty() {
            return Ok(());
        }
        for accused in self.accused(rule, &about).await? {
            if let Some(finding) = look(accused.user_id, accused.covered) {
                let about = About {
                    universe_id: accused.universe_id,
                    user_id: accused.user_id,
                    other_id: None,
                    covers_until: until,
                };
                self.record(rule, &about, finding, pass).await?;
            }
        }
        Ok(())
    }

    async fn points(&self, players: &[i32]) -> Result<BTreeMap<i32, i64>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT user_id, COALESCE(total_score, 0)::BIGINT AS points FROM player_scores
                 WHERE user_id = ANY($1)",
                &[&players],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| (row.get("user_id"), row.get("points")))
            .collect())
    }

    /// Programs that hide. Every account is looked at once a day.
    pub(super) async fn hidden(
        &self,
        batch: &mut Batch,
        pass: &mut AntiabusePass,
    ) -> Result<(), StaffError> {
        let mut accounts = self.next_accounts(batch).await?;
        let Some(rule) = self.rule(RuleKey::HiddenAutomation) else {
            return Ok(());
        };
        let (first, last) = (self.span.from / HOUR, self.span.until / HOUR);
        accounts.retain(|id| {
            last - first >= 24 || (first + 1..=last).any(|hour| hour % 24 == i64::from(id % 24))
        });
        if accounts.is_empty() {
            return Ok(());
        }
        let until = self.span.until / 1_000_000;
        let window = i64::from(rule.window_hours) * 3_600;
        for (user_id, universe_id, note, dealt) in self.players_to_watch(rule, &accounts).await? {
            let since = (until - window).max(dealt);
            let launches = self.launches(user_id, since, until).await?;
            let launched: Vec<i64> = launches.iter().map(|launch| launch.at).collect();
            let others = self.other_orders(user_id, since, until).await?;
            if ((launched.len() + others.len()) as i64) < rule.param("min_actions") {
                continue;
            }
            let calls = self.agent_calls(user_id, &others).await?;
            let times = in_order(&without_agents(&others, &calls), &launched);
            let requests = self.request_days(user_id, since, until).await?;
            let recent = times.partition_point(|at| *at <= until - 4 * DAY);
            let latest = &times[recent..];
            let steps = self.steps(user_id, latest, until).await?;
            let agreements: Vec<(i64, i64)> = steps.iter().map(|step| step.1).collect();
            let playing = Playing {
                times: &times,
                launches: &launches,
                requests: &requests,
                in_step: in_step(latest.len(), &agreements),
            };
            let Some(mut finding) = hidden_automation(rule, &playing) else {
                continue;
            };
            // The same note is not written every day.
            if !finding.opens_case(rule) && note > until - window {
                continue;
            }
            self.name_others(&mut finding, &playing, &steps);
            let about = About {
                universe_id,
                user_id,
                other_id: None,
                covers_until: self.span.until,
            };
            self.record(rule, &about, finding, pass).await?;
        }
        Ok(())
    }

    /// Fleets that the player sent, not an assistant (MCP-022).
    async fn launches(
        &self,
        user_id: i32,
        since: i64,
        until: i64,
    ) -> Result<Vec<Launch>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT EXTRACT(EPOCH FROM departed_at)::BIGINT AS at,
                        hashtextextended(concat_ws(':', mission_type, origin_planet_id,
                            origin_moon_id, target_kind, target_galaxy, target_system,
                            target_position, fleet_speed, launched_cargo_metal,
                            launched_cargo_crystal, launched_cargo_deuterium, ships::TEXT), 0) AS kind,
                        mission_type = 'expedition' AS is_expedition
                 FROM fleets
                 WHERE user_id = $1 AND mission_type <> 'trade'
                   AND departed_at > to_timestamp($2::BIGINT)
                   AND departed_at <= to_timestamp($3::BIGINT)
                   AND NOT sent_by_assistant(user_id, command_id)
                 ORDER BY departed_at, id",
                &[&user_id, &since, &until],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| Launch {
                at: row.get("at"),
                kind: row.get("kind"),
                is_expedition: row.get("is_expedition"),
            })
            .collect())
    }

    fn name_others(
        &self,
        finding: &mut Finding,
        playing: &Playing<'_>,
        steps: &[(i32, (i64, i64))],
    ) {
        if playing.in_step.is_some() {
            let close = steps.iter().filter(|(_, one)| one.0 >= 50);
            let players: Vec<i32> = close.map(|(player, _)| *player).collect();
            finding.evidence["inStepWith"] = json!(players);
        }
    }

    /// Orders for research and shipyards, in seconds.
    async fn other_orders(
        &self,
        user_id: i32,
        since: i64,
        until: i64,
    ) -> Result<Vec<i64>, StaffError> {
        let rows = self
            .transaction
            .query(
                "SELECT EXTRACT(EPOCH FROM start_time)::BIGINT AS at FROM research_queue
                 WHERE user_id = $1 AND start_time > to_timestamp($2::BIGINT) AT TIME ZONE 'UTC'
                   AND start_time <= to_timestamp($3::BIGINT) AT TIME ZONE 'UTC'
                 UNION
                 SELECT EXTRACT(EPOCH FROM queue.ordered_at)::BIGINT
                 FROM planets JOIN shipyard_queue AS queue ON queue.planet_id = planets.id
                 WHERE planets.user_id = $1 AND queue.moon_id IS NULL
                   AND queue.ordered_at > to_timestamp($2::BIGINT)
                   AND queue.ordered_at <= to_timestamp($3::BIGINT)
                 UNION
                 SELECT EXTRACT(EPOCH FROM queue.ordered_at)::BIGINT
                 FROM moons JOIN shipyard_queue AS queue ON queue.moon_id = moons.id
                 WHERE moons.user_id = $1
                   AND queue.ordered_at > to_timestamp($2::BIGINT)
                   AND queue.ordered_at <= to_timestamp($3::BIGINT)
                 ORDER BY at",
                &[&user_id, &since, &until],
            )
            .await?;
        Ok(rows.iter().map(|row| row.get("at")).collect())
    }

    async fn request_days(
        &self,
        user_id: i32,
        since: i64,
        until: i64,
    ) -> Result<Vec<RequestDay>, StaffError> {
        // A day of which a part was dealt with counts no more.
        let (first, last) = ((since / DAY + 1) as i32, (until / DAY) as i32);
        let rows = self
            .transaction
            .query(
                "SELECT (day - DATE '1970-01-01')::BIGINT AS number, orders, ordered, opened,
                        prompt, malformed
                 FROM antiabuse_request_days
                 WHERE user_id = $1 AND day >= DATE '1970-01-01' + $2::INTEGER
                   AND day <= DATE '1970-01-01' + $3::INTEGER ORDER BY day",
                &[&user_id, &first, &last],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| RequestDay {
                day: row.get("number"),
                orders: row.get("orders"),
                ordered: row.get("ordered"),
                opened: row.get("opened"),
                prompt: row.get("prompt"),
                malformed: row.get("malformed"),
            })
            .collect())
    }

    /// How far the accounts that have to do with this one act at the same moments:
    /// those on the same network, those it gave something or got something from,
    /// and those that give to the same ones.
    async fn steps(
        &self,
        user_id: i32,
        latest: &[i64],
        until: i64,
    ) -> Result<Vec<(i32, (i64, i64))>, StaffError> {
        let near = self
            .transaction
            .query(
                "WITH partner AS (
                    SELECT to_id AS id FROM antiabuse_passages
                    WHERE from_id = $1 AND at > to_timestamp($2::BIGINT) - INTERVAL '14 days'
                    UNION
                    SELECT from_id FROM antiabuse_passages
                    WHERE to_id = $1 AND at > to_timestamp($2::BIGINT) - INTERVAL '14 days'
                 ), near AS (
                    SELECT id FROM partner
                    UNION
                    SELECT passed.from_id FROM partner
                    JOIN antiabuse_passages AS passed ON passed.to_id = partner.id
                    WHERE passed.at > to_timestamp($2::BIGINT) - INTERVAL '14 days'
                    UNION
                    SELECT theirs.user_id FROM antiabuse_access AS mine
                    JOIN antiabuse_access AS theirs USING (universe_id, network_digest, day)
                    WHERE mine.user_id = $1
                      AND mine.day > (to_timestamp($2::BIGINT) AT TIME ZONE 'UTC')::DATE - 14
                 )
                 SELECT id FROM near WHERE id <> $1 ORDER BY id LIMIT $3",
                &[&user_id, &until, &COMPARED],
            )
            .await?;
        let near: Vec<(i32, Option<i32>)> = near.iter().map(|row| (row.get("id"), None)).collect();
        // Restricted accounts and bots are not looked at here either.
        let rule = self.rules.get(RuleKey::HiddenAutomation);
        let near = self.accused(rule, &near).await?;
        let near: Vec<i32> = near.iter().map(|one| one.user_id).collect();
        let rows = self
            .transaction
            .query(
                "SELECT user_id, EXTRACT(EPOCH FROM departed_at)::BIGINT AS at
                 FROM fleets
                 WHERE user_id = ANY($1) AND mission_type <> 'trade'
                   AND departed_at > to_timestamp($2::BIGINT) - INTERVAL '5 days'
                   AND departed_at <= to_timestamp($2::BIGINT)
                   AND NOT sent_by_assistant(user_id, command_id)
                 ORDER BY user_id, departed_at",
                &[&near, &until],
            )
            .await?;
        let mut theirs = Actions::new();
        for row in &rows {
            let one: i32 = row.get("user_id");
            theirs.entry(one).or_default().push(row.get("at"));
        }
        Ok(theirs
            .into_iter()
            .map(|(player, times)| (player, agreement(latest, &times)))
            .collect())
    }
}

struct KnownPair {
    accused: Accused,
    /// Who gave and who took.
    ends: (i32, i32),
    pair: Pair,
}

impl KnownPair {
    fn about(&self, covers_until: i64) -> About {
        About {
            universe_id: self.accused.universe_id,
            user_id: self.accused.user_id,
            other_id: self.accused.other_id,
            covers_until,
        }
    }
}

/// The account in the middle, and what went through it.
type Through = (i32, Vec<Gift>);

/// Passages in order of time, by pair and by account.
struct Passed {
    pairs: BTreeMap<(i32, i32), Vec<(Way, Gift)>>,
    around: BTreeMap<i32, Vec<Gift>>,
    /// In a day, by value. `None` in vacation, when the mines stand still, which
    /// says nothing about the player.
    production: BTreeMap<i32, Option<i64>>,
    points: BTreeMap<i32, i64>,
}

impl Passed {
    fn sorted(all: Vec<(Way, Gift)>) -> Self {
        let mut play = Self {
            pairs: BTreeMap::new(),
            around: BTreeMap::new(),
            production: BTreeMap::new(),
            points: BTreeMap::new(),
        };
        for (way, gift) in all {
            let pair = (gift.from, gift.to);
            play.pairs.entry(pair).or_default().push((way, gift));
            // What was lost in a battle is not given, neither to feed somebody nor to
            // be passed on.
            if way.is_battle() {
                play.around.entry(gift.from).or_default();
                play.around.entry(gift.to).or_default();
                continue;
            }
            for player in [gift.from, gift.to] {
                play.around.entry(player).or_default().push(gift);
            }
        }
        play
    }

    /// As if the two knew each other, which is the stricter look.
    fn pair(&self, from: i32, to: i32) -> Option<Pair> {
        let points = |one: i32| self.points.get(&one).copied().unwrap_or_default();
        Some(Pair {
            daily_production_value: (*self.production.get(&from)?)?,
            sender_points: points(from),
            receiver_points: points(to),
            know_each_other: true,
        })
    }
}
