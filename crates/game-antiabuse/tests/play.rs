//! The default rules against four weeks of simulated play.
//!
//! No record of real players exists. The habits below are assumptions, on the
//! generous side for gifts, loans and odd hours, so the rates are an estimate of
//! where the defaults go wrong and not a measurement. Nobody reviews a case
//! here, which is the worst case for honest players: every finding stays open.
//!
//! `cargo test -p game-antiabuse --test play -- --nocapture` prints the table.

use std::collections::BTreeMap;

use game_antiabuse::*;

const DAYS: i64 = 28;
const DAY: i64 = 86_400;

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }
    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }
    fn chance(&mut self, chance: f64) -> bool {
        self.next() < chance
    }
    /// Roughly normal.
    fn around(&mut self, middle: f64, spread: f64) -> f64 {
        middle + spread * ((0..12).map(|_| self.next()).sum::<f64>() - 6.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Habit {
    Ordinary,
    /// Gives to a stronger friend about twice a week.
    Generous,
    /// Lends every few days and gets it back.
    Lender,
    /// Sleeps three to five hours.
    Sleepless,
    /// Lives with another player; they also help each other.
    Household,
    /// Trades often with one partner and does not care about the price.
    CarelessTrader,
    PushingAccount,
    ClockBot,
    TradePusher,
}

impl Habit {
    const fn cheats(self) -> bool {
        matches!(
            self,
            Self::PushingAccount | Self::ClockBot | Self::TradePusher
        )
    }
}

struct Player {
    habit: Habit,
    points: i64,
    production: i64,
    /// (second, receiver, value)
    sent: Vec<(i64, usize, i64)>,
    /// (second, partner, given, received)
    trades: Vec<(i64, usize, i64, i64)>,
    actions: Vec<i64>,
}

fn population() -> Vec<Player> {
    let mut dice = Dice(0x5eed_1234_abcd_0001);
    let count = 3_000;
    let mut players: Vec<Player> = (0..count)
        .map(|index| {
            let habit = match index % 100 {
                0..=2 => Habit::Generous,
                3..=5 => Habit::Lender,
                6..=7 => Habit::Sleepless,
                8..=17 => Habit::Household,
                18..=20 => Habit::CarelessTrader,
                21 => Habit::PushingAccount,
                22 => Habit::ClockBot,
                23 => Habit::TradePusher,
                _ => Habit::Ordinary,
            };
            let points = (10_f64).powf(dice.between(2.3, 5.3)) as i64;
            Player {
                habit,
                points,
                // About 60,000 at 1,000 points and 1.5 million at 100,000.
                production: (60.0 * (points as f64).powf(0.7) * 8.0) as i64,
                sent: Vec::new(),
                trades: Vec::new(),
                actions: Vec::new(),
            }
        })
        .collect();
    for index in 0..count {
        let habit = players[index].habit;
        let production = players[index].production as f64;
        let friend = match habit {
            // Next to each other in pairs.
            Habit::Household => {
                let place = index % 100 - 8;
                index - place + (place ^ 1)
            }
            _ => (index + 100 * (1 + (dice.next() * 20.0) as usize)) % count,
        };
        // Whoever pushes, pushes upwards.
        if matches!(habit, Habit::PushingAccount | Habit::Generous) {
            players[friend].points = players[friend].points.max(players[index].points + 1);
        }
        if habit.cheats() {
            players[index].points = players[index].points.max(1_500);
        }
        for day in 0..DAYS {
            let at = day * DAY + dice.between(8.0, 23.0) as i64 * 3_600;
            let (chance, low, high) = match habit {
                Habit::Generous => (2.0 / 7.0, 0.2, 0.9),
                Habit::PushingAccount => (0.8, 0.6, 1.0),
                Habit::Household => (0.05, 0.1, 1.2),
                _ => (0.01, 0.1, 1.2),
            };
            if dice.chance(chance) {
                let value = production * dice.between(low, high);
                players[index].sent.push((at, friend, value as i64));
            }
            if habit == Habit::Lender && dice.chance(0.15) {
                let value = (production * dice.between(0.8, 2.5)) as i64;
                players[index].sent.push((at, friend, value));
                let back = at + (dice.between(1.0, 4.0) * DAY as f64) as i64;
                players[friend].sent.push((back, index, value));
            }
            let (trades, middle) = match habit {
                Habit::CarelessTrader => (0.5, 0.95),
                Habit::TradePusher => (0.8, 0.52),
                _ => (0.03, 1.0),
            };
            if dice.chance(trades) {
                let given = production * dice.between(0.2, 0.8);
                // The market allows factors from 1/2 to 2.
                let factor = dice.around(middle, 0.15).clamp(0.5, 2.0);
                players[index]
                    .trades
                    .push((at, friend, given as i64, (given * factor) as i64));
            }
            if habit == Habit::ClockBot {
                for step in 0..96 {
                    let late = dice.between(0.0, 2.0) as i64;
                    players[index].actions.push(day * DAY + step * 900 + late);
                }
                continue;
            }
            let sleep = if habit == Habit::Sleepless {
                dice.between(3.0, 5.0)
            } else {
                dice.around(7.5, 0.6).max(4.0)
            };
            let mut hour = sleep;
            while hour < 24.0 {
                let start = day * DAY + (hour * 3_600.0) as i64;
                for click in 0..dice.between(1.0, 6.0) as i64 {
                    let pause = dice.between(8.0, 40.0) as i64;
                    players[index].actions.push(start + click * pause);
                }
                hour += if habit == Habit::Sleepless {
                    dice.between(0.3, 2.5)
                } else {
                    dice.between(0.5, 5.0)
                };
            }
        }
        players[index].actions.sort_unstable();
    }
    players
}

/// Runs the rules once a day, as the scheduler does more often, with a finding
/// covering what it was made of.
fn findings_of(players: &[Player], index: usize) -> Vec<(i64, i32, RuleKey)> {
    let player = &players[index];
    let mut found = Vec::new();
    let rule = Rule::default_for(RuleKey::Pushing);
    let mut covered: BTreeMap<usize, i64> = BTreeMap::new();
    for day in 1..=DAYS + 4 {
        let now = day * DAY;
        let from = now - i64::from(rule.window_hours) * 3_600;
        let mut sums: BTreeMap<usize, (i64, i64)> = BTreeMap::new();
        for (at, to, value) in &player.sent {
            if *at < now && *at >= from.max(covered.get(to).copied().unwrap_or(0)) {
                let sum = sums.entry(*to).or_default();
                *sum = (sum.0 + 1, sum.1 + value);
            }
        }
        for (to, (transports, sent_value)) in sums {
            let back = now - rule.param("return_hours") * 3_600;
            let between = |from: &Player, receiver: usize| -> i64 {
                from.sent
                    .iter()
                    .filter(|(at, to, _)| *to == receiver && (back..now).contains(at))
                    .map(|(_, _, value)| value)
                    .sum()
            };
            let balance_value = between(player, to) - between(&players[to], index);
            let seen = Transfers {
                transports,
                sent_value,
                balance_value,
                daily_production_value: player.production,
                sender_points: player.points,
                receiver_points: players[to].points,
            };
            if let Some(finding) = pushing(&rule, seen) {
                covered.insert(to, now);
                found.push((now, finding.severity, RuleKey::Pushing));
            }
        }
    }
    let window = i64::from(Rule::default_for(RuleKey::Automation).window_hours) * 3_600;
    for step in 1..=DAYS * DAY / window {
        let (from, to) = ((step - 1) * window, step * window);
        let times: Vec<i64> = player
            .actions
            .iter()
            .copied()
            .filter(|at| (from..to).contains(at))
            .collect();
        if let Some(finding) = automation(&Rule::default_for(RuleKey::Automation), &times) {
            found.push((to, finding.severity, RuleKey::Automation));
        }
        let mut sums: BTreeMap<usize, (i64, i64, i64)> = BTreeMap::new();
        for (at, partner, given, received) in &player.trades {
            if (from..to).contains(at) {
                let sum = sums.entry(*partner).or_default();
                *sum = (sum.0 + 1, sum.1 + given, sum.2 + received);
            }
        }
        for (trades, given_value, received_value) in sums.into_values() {
            let seen = Trades {
                trades,
                given_value,
                received_value,
                daily_production_value: player.production,
            };
            let rule = Rule::default_for(RuleKey::OneSidedTrade);
            if let Some(finding) = one_sided_trade(&rule, seen) {
                found.push((to, finding.severity, RuleKey::OneSidedTrade));
            }
        }
    }
    found
}

#[test]
fn how_often_the_defaults_are_wrong() {
    let players = population();
    let repeated = Rule::default_for(RuleKey::RepeatedViolations);
    // Players, with a case, with a finding that counts, banned.
    let mut table: BTreeMap<Habit, [usize; 4]> = BTreeMap::new();
    for index in 0..players.len() {
        let found = findings_of(&players, index);
        let banned = (1..=DAYS + 4).any(|day| {
            let now = day * DAY;
            let from = now - i64::from(repeated.window_hours) * 3_600;
            let unresolved: Vec<(i64, i32)> = found
                .iter()
                .filter(|(at, _, _)| (from..=now).contains(at))
                .map(|(at, severity, _)| (*at, *severity))
                .collect();
            violations_that_ban(&repeated, &unresolved).is_some()
        });
        let row = table.entry(players[index].habit).or_default();
        row[0] += 1;
        row[1] += usize::from(found.iter().any(|(_, severity, _)| *severity > 1));
        row[2] += usize::from(found.iter().any(|(_, severity, _)| *severity > 2));
        row[3] += usize::from(banned);
    }
    println!("habit             players  case  counts  banned (in {DAYS} days, no review)");
    let mut honest = [0; 4];
    for (habit, row) in &table {
        println!(
            "{:<17} {:>7} {:>4.1}% {:>5.1}% {:>5.1}%",
            format!("{habit:?}"),
            row[0],
            100.0 * row[1] as f64 / row[0] as f64,
            100.0 * row[2] as f64 / row[0] as f64,
            100.0 * row[3] as f64 / row[0] as f64,
        );
        if !habit.cheats() {
            for (sum, value) in honest.iter_mut().zip(row) {
                *sum += value;
            }
        }
    }
    println!("honest together: {honest:?}");
    let share = |habit: Habit, column: usize| {
        let row = table[&habit];
        row[column] as f64 / row[0] as f64
    };
    assert!(share(Habit::PushingAccount, 3) > 0.9);
    assert!(share(Habit::ClockBot, 3) > 0.9);
    assert!(share(Habit::TradePusher, 3) > 0.7);
    assert_eq!(share(Habit::Sleepless, 3), 0.0);
    assert!(share(Habit::Ordinary, 3) < 0.005);
    assert!(share(Habit::Household, 3) < 0.02);
}
