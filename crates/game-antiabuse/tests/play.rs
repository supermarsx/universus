//! The simulation that the defaults were tuned on: four weeks of play. What the
//! defaults are worth is asked in `judge.rs` and, with a third set of habits, in
//! `third.rs`.
//!
//! `cargo test -p game-antiabuse --test play -- --nocapture` prints the table.

mod common;

use common::{table, Dice, Player, World, DAY};

const DAYS: i64 = 28;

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

fn population() -> World<Habit> {
    let mut dice = Dice(0x5eed_1234_abcd_0001);
    let count = 3_000;
    let mut players: Vec<Player<Habit>> = (0..count)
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
            Player::new(habit, points)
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
    World {
        days: DAYS,
        players,
        treasuries: Vec::new(),
    }
}

#[test]
fn what_the_defaults_were_tuned_on() {
    let (rows, honest, _) = table(&population(), Habit::cheats);
    let share = |count: usize, habit| count as f64 / rows[&habit].players as f64;
    assert_eq!(honest.banned, 0);
    assert!(share(rows[&Habit::ClockBot].banned, Habit::ClockBot) > 0.95);
    for habit in [Habit::PushingAccount, Habit::TradePusher] {
        assert!(
            share(rows[&habit].with_case, habit) >= 0.9,
            "{habit:?} gets a case"
        );
        assert_eq!(rows[&habit].banned, 0, "{habit:?} waits for a person");
    }
}
