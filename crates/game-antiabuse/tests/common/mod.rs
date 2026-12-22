//! Simulated players and the rules that look at them.
//!
//! No record of real players exists. The habits are assumptions, so the rates
//! say where the defaults go wrong and measure nothing. Nobody reviews a
//! finding here, which is the worst case for bans; cases are closed after a while.
#![allow(dead_code)]

use std::collections::BTreeMap;

use game_antiabuse::*;

pub const DAY: i64 = 86_400;
/// Somebody looks this often. In the game it is every few minutes.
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
    /// Never below zero, and now and then much longer, like a reaction.
    pub fn skewed(&mut self, mean: f64, spread: f64) -> f64 {
        let variance = (1.0 + (spread / mean).powi(2)).ln();
        (mean.ln() - variance / 2.0 + variance.sqrt() * self.around(0.0, 1.0)).exp()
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
    /// When an agent acted for the player, as the policy for MCP allows.
    pub agent_calls: Vec<(i64, i64)>,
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
            agent_calls: Vec::new(),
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

#[derive(Debug, Clone)]
pub struct Found {
    pub at: i64,
    pub rule: RuleKey,
    pub other: Option<usize>,
    pub severity: i32,
    /// Whether it may count towards a ban although nobody looked at it.
    pub may_be_strong: bool,
    pub finding: Finding,
}

/// Staff close a case two days after it was opened, without a measure.
const CASE_TAKES: i64 = 2 * DAY;
const MICROS: i64 = 1_000_000;

type History = BTreeMap<(usize, usize), Vec<Exchange>>;

fn pass_on(history: &mut History, at: i64, from: usize, to: usize, given: i64, received: i64) {
    let at = at * MICROS;
    let mut add = |pair, given, received| {
        history.entry(pair).or_default().push(Exchange {
            at,
            given,
            received,
        });
    };
    add((from, to), given, received);
    add((to, from), received, given);
}

/// What the rules find, by the code that also looks at the database.
pub fn findings<H: Sync>(world: &World<H>) -> Vec<Vec<Found>> {
    // Every player is alone here, so several can be looked at at once.
    let indices: Vec<usize> = (0..world.players.len()).collect();
    let mut all: Vec<Vec<Found>> = std::thread::scope(|scope| {
        let threads: Vec<_> = indices
            .chunks(indices.len().div_ceil(8).max(1))
            .map(|part| {
                scope.spawn(|| {
                    part.iter()
                        .map(|index| rhythm(world, *index))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    let (mut sent, mut traded, mut taken) = (History::new(), History::new(), History::new());
    for (index, player) in world.players.iter().enumerate() {
        for (at, to, value) in &player.sent {
            pass_on(&mut sent, *at, index, *to, *value, 0);
        }
        for (at, partner, given, received) in &player.trades {
            pass_on(&mut traded, *at, index, *partner, *given, *received);
        }
    }
    for treasury in &world.treasuries {
        for passage in passages(&ledger(treasury), [1, 1, 1]) {
            let (from, to) = (passage.from as usize, passage.to as usize);
            pass_on(&mut taken, passage.at, from, to, passage.value, 0);
        }
    }
    for (key, mut history) in [
        (RuleKey::Pushing, sent),
        (RuleKey::OneSidedTrade, traded),
        (RuleKey::AllianceTreasury, taken),
    ] {
        let rule = Rule::default_for(key);
        let balance_hours = match key {
            RuleKey::Pushing => rule.param("return_hours"),
            RuleKey::AllianceTreasury => rule.param("deposit_hours"),
            _ => i64::from(rule.window_hours),
        };
        for ((from, to), exchanges) in &mut history {
            exchanges.sort_by_key(|exchange| exchange.at);
            let (giver, taker) = (&world.players[*from], &world.players[*to]);
            let judge = |sums: Sums| {
                if key == RuleKey::OneSidedTrade {
                    return one_sided_trade(
                        &rule,
                        Trades {
                            trades: sums.times,
                            given_value: sums.given,
                            received_value: sums.received,
                            daily_production_value: giver.production,
                        },
                    );
                }
                let seen = Transfers {
                    transports: sums.times,
                    sent_value: sums.given,
                    balance_value: sums.balance,
                    daily_production_value: giver.production,
                    sender_points: giver.points,
                    receiver_points: taker.points,
                };
                pushing(&rule, seen)
            };
            // About the one who took it, if it went through a treasury.
            let (about, other) = if key == RuleKey::AllianceTreasury {
                (*to, *from)
            } else {
                (*from, *to)
            };
            // Somebody looks every six hours, so a loan is judged when it is given.
            let (mut covered, mut after) = (None, 0);
            for end in 1..=exchanges.len() {
                let last = exchanges[end - 1].at;
                if exchanges
                    .get(end)
                    .is_some_and(|next| next.at / (LOOK * MICROS) == last / (LOOK * MICROS))
                {
                    continue;
                }
                let seen = &exchanges[..end];
                for (at, finding) in occasions(&rule, seen, after, covered, balance_hours, judge) {
                    covered = Some(at);
                    all[about].push(Found {
                        at: at / MICROS,
                        rule: key,
                        other: Some(other),
                        severity: finding.severity,
                        may_be_strong: true,
                        finding,
                    });
                }
                after = last;
            }
        }
    }
    all
}

fn ledger(treasury: &[(i64, usize, i64)]) -> Vec<LedgerLine> {
    let mut moves = treasury.to_vec();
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
    lines
}

/// Automation.
fn rhythm<H>(world: &World<H>, index: usize) -> Vec<Found> {
    let mut found = Vec::new();
    let rule = Rule::default_for(RuleKey::Automation);
    let mut times: Vec<i64> = world.players[index].actions.clone();
    times.sort_unstable();
    // The query unites actions of the same second.
    times.dedup();
    let times = without_agents(&times, &world.players[index].agent_calls);
    let (mut dealt, mut now) = (Dealt::default(), LOOK);
    while now <= (world.days + 1) * DAY {
        let since = now - i64::from(rule.window_hours) * 3_600;
        let start = times.partition_point(|at| *at <= since);
        let end = times.partition_point(|at| *at <= now);
        if let Some(finding) = automation(&rule, &times[start..end], dealt) {
            match finding.evidence["level"].as_str() {
                Some("note") => dealt.note = now,
                Some("case") => dealt.case = now,
                _ => dealt.beyond_a_person = now,
            }
            found.push(Found {
                at: now,
                rule: rule.key,
                other: None,
                severity: finding.severity,
                may_be_strong: may_ban_unseen(rule.key, &finding.evidence),
                finding,
            });
        }
        now += LOOK;
    }
    found
}

/// Raises repeated notes as the database does, and returns when cases opened.
pub fn cases(found: &mut [Found]) -> Vec<i64> {
    found.sort_by_key(|found| found.at);
    let repeated = Rule::default_for(RuleKey::RepeatedNotes);
    let window = i64::from(repeated.window_hours) * 3_600;
    let mut opened: Vec<i64> = Vec::new();
    // Notes that no closed case has dealt with, by their place.
    let mut waiting: Vec<usize> = Vec::new();
    let mut in_case: Vec<usize> = Vec::new();
    for index in 0..found.len() {
        let at = found[index].at;
        let is_open = opened.last().is_some_and(|start| at < start + CASE_TAKES);
        if !is_open {
            in_case.clear();
        }
        let rule = Rule::default_for(found[index].rule);
        if found[index].finding.adds_up(&rule) {
            let same = |other: &&usize| {
                let other = &found[**other];
                (other.rule, other.other) == (found[index].rule, found[index].other)
                    && other.at > at - window
            };
            let earlier: Vec<i64> = waiting
                .iter()
                .chain(&in_case)
                .filter(same)
                .map(|other| found[*other].finding.percent_given().unwrap_or_default())
                .collect();
            let (notes, given) = (earlier.len() as i64, earlier.iter().sum());
            let finding = found[index].finding.clone();
            if let Some(raised) = finding.raised(&repeated, notes, given) {
                found[index].severity = raised.severity;
                found[index].may_be_strong = false;
            }
            waiting.push(index);
        }
        if found[index].severity >= CASE_SEVERITY && !is_open {
            opened.push(at);
        }
        if opened.last().is_some_and(|start| at < start + CASE_TAKES) {
            in_case.append(&mut waiting);
        }
    }
    opened
}

/// Whether nobody's review is needed for a ban, with the rules in `strong`.
pub fn banned(found: &[Found], strong: impl Fn(RuleKey) -> bool) -> bool {
    let rule = Rule::default_for(RuleKey::RepeatedViolations);
    let window = i64::from(rule.window_hours) * 3_600;
    found.iter().any(|last| {
        let counted: Vec<(i64, i32)> = found
            .iter()
            .filter(|found| (last.at - window..=last.at).contains(&found.at))
            .filter(|found| counts_towards_ban(found.may_be_strong && strong(found.rule), None))
            .map(|found| (found.at, found.severity))
            .collect();
        violations_that_ban(&rule, &counted).is_some()
    })
}

/// Players, and how many of them have a note or more, a case, and a ban without
/// anybody's review, by the defaults.
#[derive(Debug, Clone, Copy, Default)]
pub struct Row {
    pub players: usize,
    pub noted: usize,
    pub with_case: usize,
    /// One player can have several.
    pub cases: usize,
    pub banned: usize,
}

impl Row {
    fn add(&mut self, other: Row) {
        self.players += other.players;
        self.noted += other.noted;
        self.with_case += other.with_case;
        self.cases += other.cases;
        self.banned += other.banned;
    }
    fn print(&self, name: &str) {
        let share = |count: usize| 100.0 * count as f64 / self.players.max(1) as f64;
        println!(
            "{name:<20} {:>7} {:>6.1}% {:>6.1}% {:>7} {:>6.1}%",
            self.players,
            share(self.noted),
            share(self.with_case),
            self.cases,
            share(self.banned),
        );
    }
}

/// Prints the table and returns the rows of each habit, and of all honest and
/// all cheating players.
pub fn table<H: Copy + Sync + Ord + std::fmt::Debug>(
    world: &World<H>,
    cheats: impl Fn(H) -> bool,
) -> (BTreeMap<H, Row>, Row, Row) {
    let mut rows: BTreeMap<H, Row> = BTreeMap::new();
    for (player, mut found) in world.players.iter().zip(findings(world)) {
        let opened = cases(&mut found);
        rows.entry(player.habit).or_default().add(Row {
            players: 1,
            noted: usize::from(!found.is_empty()),
            with_case: usize::from(!opened.is_empty()),
            cases: opened.len(),
            banned: usize::from(banned(&found, |key| Rule::default_for(key).strong_evidence)),
        });
    }
    println!("habit                players   noted    case   cases  banned");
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
    let players = (honest.players + cheating.players) as f64 / 1_000.0;
    let weekly = |row: Row| row.cases as f64 / players / (world.days as f64 / 7.0);
    println!(
        "cases a week for 1,000 players: {:.1} about honest and {:.1} about cheating ones",
        weekly(honest),
        weekly(cheating)
    );
    (rows, honest, cheating)
}
