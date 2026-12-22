//! Simulated players and the rules that look at them.
//!
//! No record of real players exists. The habits are assumptions, so the rates
//! say where the defaults go wrong and measure nothing. Nobody reviews a case
//! here, which is the worst case: every finding stays open.
#![allow(dead_code)]

use std::collections::BTreeMap;

use game_antiabuse::*;

pub const DAY: i64 = 86_400;
const LOOK: i64 = 6 * 3_600;

pub struct Dice(pub u64);

impl Dice {
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }
    pub fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }
    pub fn chance(&mut self, chance: f64) -> bool {
        self.next() < chance
    }
    /// Roughly normal.
    pub fn around(&mut self, middle: f64, spread: f64) -> f64 {
        middle + spread * ((0..12).map(|_| self.next()).sum::<f64>() - 6.0)
    }
}

pub struct Player<H> {
    pub habit: H,
    pub points: i64,
    pub production: i64,
    /// (second, receiver, value)
    pub sent: Vec<(i64, usize, i64)>,
    /// (second, partner, given, received)
    pub trades: Vec<(i64, usize, i64, i64)>,
    pub actions: Vec<i64>,
}

impl<H> Player<H> {
    pub fn new(habit: H, points: i64) -> Self {
        Self {
            habit,
            points,
            // About 60,000 at 1,000 points and 1.5 million at 100,000.
            production: (60.0 * (points as f64).powf(0.7) * 8.0) as i64,
            sent: Vec::new(),
            trades: Vec::new(),
            actions: Vec::new(),
        }
    }
}

pub struct World<H> {
    pub days: i64,
    pub players: Vec<Player<H>>,
    /// For each treasury what members paid in and took out, in any order:
    /// (second, member, value), negative for a withdrawal.
    pub treasuries: Vec<Vec<(i64, usize, i64)>>,
}

#[derive(Debug, Clone, Copy)]
pub struct Found {
    pub at: i64,
    pub rule: RuleKey,
    pub severity: i32,
}

/// The rules on a sliding window every six hours. The scheduler looks more
/// often. A finding covers what it was made of, as in the database.
pub fn findings<H>(world: &World<H>) -> Vec<Vec<Found>> {
    let mut all: Vec<Vec<Found>> = (0..world.players.len())
        .map(|index| own_findings(world, index))
        .collect();
    let rule = Rule::default_for(RuleKey::AllianceTreasury);
    for treasury in &world.treasuries {
        let mut moves = treasury.clone();
        moves.sort_unstable();
        let mut stock = 0;
        let mut lines = Vec::new();
        for (at, member, value) in moves {
            // Nobody takes more than there is.
            let value = value.max(-stock);
            if value == 0 {
                continue;
            }
            stock += value;
            lines.push(LedgerLine {
                at,
                player: Some(member as i32),
                movement: if value > 0 {
                    Movement::Deposit
                } else {
                    Movement::Withdrawal
                },
                amounts: [value.abs(), 0, 0],
                after: [stock, 0, 0],
            });
        }
        let mut pairs: BTreeMap<(usize, usize), Vec<(i64, i64)>> = BTreeMap::new();
        for passage in passages(&lines, [1, 1, 1]) {
            pairs
                .entry((passage.from as usize, passage.to as usize))
                .or_default()
                .push((passage.at, passage.value));
        }
        for ((from, to), values) in &pairs {
            let none = Vec::new();
            let back = pairs.get(&(*to, *from)).unwrap_or(&none);
            let hits = one_way(
                &rule,
                rule.param("deposit_hours"),
                world,
                (*from, *to),
                values,
                back,
                alliance_treasury,
            );
            // About the one who took it.
            all[*to].extend(hits);
        }
    }
    for found in &mut all {
        found.sort_by_key(|found| found.at);
    }
    all
}

type Judge = fn(&Rule, Transfers) -> Option<Finding>;

fn one_way<H>(
    rule: &Rule,
    balance_hours: i64,
    world: &World<H>,
    (from, to): (usize, usize),
    values: &[(i64, i64)],
    back: &[(i64, i64)],
    judge: Judge,
) -> Vec<Found> {
    let (mut hits, mut covered) = (Vec::new(), 0);
    let sum = |list: &[(i64, i64)], since: i64, now: i64| {
        list.iter()
            .filter(|(at, _)| (since..now).contains(at))
            .fold((0, 0), |sum, (_, value)| (sum.0 + 1, sum.1 + value))
    };
    let mut now = LOOK;
    while now <= (world.days + 4) * DAY {
        let since = covered.max(now - i64::from(rule.window_hours) * 3_600);
        let (transports, sent_value) = sum(values, since, now);
        if transports > 0 {
            let long = now - balance_hours * 3_600;
            let seen = Transfers {
                transports,
                sent_value,
                balance_value: sum(values, long, now).1 - sum(back, long, now).1,
                daily_production_value: world.players[from].production,
                sender_points: world.players[from].points,
                receiver_points: world.players[to].points,
            };
            if let Some(finding) = judge(rule, seen) {
                covered = now;
                hits.push(Found {
                    at: now,
                    rule: rule.key,
                    severity: finding.severity,
                });
            }
        }
        now += LOOK;
    }
    hits
}

fn own_findings<H>(world: &World<H>, index: usize) -> Vec<Found> {
    let player = &world.players[index];
    let mut found = Vec::new();
    let rule = Rule::default_for(RuleKey::Pushing);
    let to_whom = |from: &Player<H>, to: usize| -> Vec<(i64, i64)> {
        from.sent
            .iter()
            .filter(|(_, receiver, _)| *receiver == to)
            .map(|(at, _, value)| (*at, *value))
            .collect()
    };
    let mut receivers: Vec<usize> = player.sent.iter().map(|sent| sent.1).collect();
    receivers.sort_unstable();
    receivers.dedup();
    for to in receivers {
        found.extend(one_way(
            &rule,
            rule.param("return_hours"),
            world,
            (index, to),
            &to_whom(player, to),
            &to_whom(&world.players[to], index),
            pushing,
        ));
    }

    let rule = Rule::default_for(RuleKey::Automation);
    let mut times: Vec<i64> = player.actions.clone();
    times.sort_unstable();
    // The query unites actions of the same second.
    times.dedup();
    let trade_rule = Rule::default_for(RuleKey::OneSidedTrade);
    let mut trade_cover: BTreeMap<usize, i64> = BTreeMap::new();
    let (mut covered, mut now) = (0, LOOK);
    while now <= (world.days + 4) * DAY {
        let since = covered.max(now - i64::from(rule.window_hours) * 3_600);
        let start = times.partition_point(|at| *at <= since);
        let end = times.partition_point(|at| *at <= now);
        if let Some(finding) = automation(&rule, &times[start..end.max(start)]) {
            covered = now;
            found.push(Found {
                at: now,
                rule: rule.key,
                severity: finding.severity,
            });
        }
        let since = now - i64::from(trade_rule.window_hours) * 3_600;
        let mut sums: BTreeMap<usize, (i64, i64, i64)> = BTreeMap::new();
        for (at, partner, given, received) in &player.trades {
            let from = since.max(trade_cover.get(partner).copied().unwrap_or(0));
            if (from..now).contains(at) {
                let sum = sums.entry(*partner).or_default();
                *sum = (sum.0 + 1, sum.1 + given, sum.2 + received);
            }
        }
        for (partner, (trades, given_value, received_value)) in sums {
            let seen = Trades {
                trades,
                given_value,
                received_value,
                daily_production_value: player.production,
            };
            if let Some(finding) = one_sided_trade(&trade_rule, seen) {
                trade_cover.insert(partner, now);
                found.push(Found {
                    at: now,
                    rule: trade_rule.key,
                    severity: finding.severity,
                });
            }
        }
        now += LOOK;
    }
    found
}

/// Whether nobody's review is needed for a ban, with the rules in `strong`.
pub fn banned(found: &[Found], strong: impl Fn(RuleKey) -> bool) -> bool {
    let rule = Rule::default_for(RuleKey::RepeatedViolations);
    let window = i64::from(rule.window_hours) * 3_600;
    found.iter().any(|last| {
        let counted: Vec<(i64, i32)> = found
            .iter()
            .filter(|found| (last.at - window..=last.at).contains(&found.at))
            .filter(|found| counts_towards_ban(strong(found.rule), None))
            .map(|found| (found.at, found.severity))
            .collect();
        violations_that_ban(&rule, &counted).is_some()
    })
}

/// Players, and the shares of those with a case, with a finding of severity 3,
/// banned by the defaults, and banned if staff make every rule strict.
#[derive(Debug, Clone, Copy, Default)]
pub struct Row {
    pub players: usize,
    pub case: usize,
    pub severe: usize,
    pub banned: usize,
    pub strict: usize,
}

impl Row {
    fn add(&mut self, other: Row) {
        self.players += other.players;
        self.case += other.case;
        self.severe += other.severe;
        self.banned += other.banned;
        self.strict += other.strict;
    }
    fn print(&self, name: &str) {
        let share = |count: usize| 100.0 * count as f64 / self.players.max(1) as f64;
        println!(
            "{name:<20} {:>7} {:>5.1}% {:>7.1}% {:>7.1}% {:>7.1}%",
            self.players,
            share(self.case),
            share(self.severe),
            share(self.banned),
            share(self.strict),
        );
    }
}

/// Prints the table and returns the rows of each habit, and of all honest and
/// all cheating players.
pub fn table<H: Copy + Ord + std::fmt::Debug>(
    world: &World<H>,
    cheats: impl Fn(H) -> bool,
) -> (BTreeMap<H, Row>, Row, Row) {
    let mut rows: BTreeMap<H, Row> = BTreeMap::new();
    for (player, found) in world.players.iter().zip(findings(world)) {
        rows.entry(player.habit).or_default().add(Row {
            players: 1,
            case: usize::from(found.iter().any(|found| found.severity > 1)),
            severe: usize::from(found.iter().any(|found| found.severity > 2)),
            banned: usize::from(banned(&found, |key| Rule::default_for(key).strong_evidence)),
            strict: usize::from(banned(&found, RuleKey::can_be_strong)),
        });
    }
    println!("habit                players   case  severe  banned  if strict");
    let (mut honest, mut cheating) = (Row::default(), Row::default());
    for (habit, row) in &rows {
        row.print(&format!("{habit:?}"));
        if cheats(*habit) {
            cheating.add(*row);
        } else {
            honest.add(*row);
        }
    }
    honest.print("HONEST");
    cheating.print("CHEATING");
    (rows, honest, cheating)
}
