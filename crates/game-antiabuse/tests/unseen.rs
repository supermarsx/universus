//! Honest habits that no limit was chosen by, and programs of several kinds.
//! Four weeks each. Do not tune on this one; `play.rs` is there for that.
//!
//! The habits are inventions, so this is no measurement. It says whether an
//! attentive person who does one of these things is banned by a machine.
//!
//! `cargo test -p game-antiabuse --test unseen -- --nocapture` prints the tables.

mod common;

use common::{table, Dice, Player, World, DAY};

const DAYS: i64 = 28;
const END: f64 = (DAYS * DAY) as f64;
const HOUR: f64 = 3_600.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Habit {
    /// Early, late and night shifts, a week each.
    ShiftWorker,
    /// Two people, twelve time zones apart, on one account.
    TwoPeople,
    /// Sets an alarm for the return of the fleet, day and night.
    AlarmClock,
    /// A long timer on the phone and a short one on the computer.
    PhoneAndComputer,
    /// The browser says every quarter of an hour that it is time.
    BrowserReminder,
    /// Eighteen hours a day, hundreds of orders.
    AllianceLeader,
    /// In a universe of tenfold speed the fleets are back after minutes.
    TenfoldSpeed,
    /// An agent plays around the clock, as the policy for MCP allows.
    AgentByMcp,
    /// Clicks in the second in which the countdown ends, and misses few.
    SharpEye,
    /// A baby that wakes up every two hours, for four weeks.
    NewParent,
    /// Thirty-six hours without sleep every weekend.
    LongWeekend,
    /// At the full hour of every hour at work, by the calendar.
    OfficeCalendar,
    /// The fleet flies while the player sleeps, exactly as long every day.
    SameTimeEveryDay,
    /// Sends spies to a long list of targets, twice a day.
    ListOfTargets,

    /// Every ten minutes, day and night.
    NaiveBot,
    /// Waits for the return of its fleet, which takes an hour, and sends five.
    NaiveRaider,
    /// Every ten minutes, but not at night.
    NaiveWithNight,
    /// Waits for five to thirty minutes, day and night.
    RandomBot,
    /// One to thirty seconds after the countdown, day and night.
    RandomRaider,
    /// Random pauses, a night of six to eight hours, and breaks.
    CarefulBot,
    /// Like a player with a countdown, in the evening.
    CarefulRaider,
}

impl Habit {
    const HONEST: [Self; 14] = [
        Self::ShiftWorker,
        Self::TwoPeople,
        Self::AlarmClock,
        Self::PhoneAndComputer,
        Self::BrowserReminder,
        Self::AllianceLeader,
        Self::TenfoldSpeed,
        Self::AgentByMcp,
        Self::SharpEye,
        Self::NewParent,
        Self::LongWeekend,
        Self::OfficeCalendar,
        Self::SameTimeEveryDay,
        Self::ListOfTargets,
    ];
    const PROGRAMS: [Self; 7] = [
        Self::NaiveBot,
        Self::NaiveRaider,
        Self::NaiveWithNight,
        Self::RandomBot,
        Self::RandomRaider,
        Self::CarefulBot,
        Self::CarefulRaider,
    ];
}

fn midnight(day: i64) -> f64 {
    (day * DAY) as f64
}

/// Looks in between two moments and orders something each time.
fn visits(dice: &mut Dice, from: f64, to: f64, pause: (f64, f64), most: f64, out: &mut Vec<f64>) {
    let mut start = from + dice.between(0.0, pause.0) * HOUR;
    while start < to {
        let mut at = start;
        for _ in 0..dice.between(1.0, most) as i64 {
            out.push(at);
            at += dice.skewed(20.0, 25.0);
        }
        start = at + dice.between(pause.0, pause.1) * HOUR;
    }
}

/// Sends a fleet again whenever it is back. `miss` is how often something else is
/// more important for a while.
fn countdown(
    dice: &mut Dice,
    (from, to): (f64, f64),
    trip: f64,
    reaction: (f64, f64),
    miss: f64,
    out: &mut Vec<f64>,
) {
    let mut at = from;
    while at < to {
        out.push(at);
        at += trip + dice.skewed(reaction.0, reaction.1);
        if dice.chance(miss) {
            at += dice.skewed(400.0, 600.0);
        }
    }
}

fn honest_day(habit: Habit, day: i64, trips: (f64, f64), dice: &mut Dice, out: &mut Vec<f64>) {
    let (start, (trip, other)) = (midnight(day), trips);
    let rise = start + dice.around(7.5, 0.7) * HOUR;
    let bed = start + dice.around(23.3, 0.5) * HOUR;
    match habit {
        Habit::ShiftWorker => {
            // Work leaves time for a short look now and then.
            let (up, down) = [(4.5, 21.0), (9.0, 25.0), (15.5, 31.5)][(day / 7) as usize % 3];
            visits(
                dice,
                start + up * HOUR,
                start + down * HOUR,
                (0.4, 2.5),
                6.0,
                out,
            );
        }
        Habit::TwoPeople => {
            let noon = start + dice.around(19.5, 0.8) * HOUR;
            visits(dice, rise, noon, (0.2, 2.5), 7.0, out);
            visits(dice, noon, start + 31.0 * HOUR, (0.2, 2.5), 7.0, out);
        }
        Habit::PhoneAndComputer => {
            let evening = start + dice.between(17.0, 18.5) * HOUR;
            countdown(dice, (evening, bed), trip, (4.0, 3.0), 0.05, out);
            countdown(dice, (rise, bed), other * 3.0, (90.0, 200.0), 0.1, out);
        }
        Habit::BrowserReminder => {
            for quarter in 0..58 {
                if dice.chance(0.75) {
                    let at = start + (8.0 + f64::from(quarter) / 4.0) * HOUR;
                    out.push(at + dice.skewed(9.0, 8.0));
                }
            }
        }
        Habit::AllianceLeader => {
            let early = start + dice.around(6.0, 0.5) * HOUR;
            visits(dice, early, early + 18.0 * HOUR, (0.03, 0.7), 12.0, out);
        }
        Habit::TenfoldSpeed => {
            for _ in 0..3 {
                let from = start + dice.between(9.0, 21.0) * HOUR;
                let to = from + dice.between(0.5, 2.5) * HOUR;
                countdown(dice, (from, to), 100.0 + trip / 5.0, (2.5, 1.5), 0.04, out);
            }
        }
        Habit::SharpEye => {
            let evening = start + dice.between(17.0, 20.0) * HOUR;
            countdown(dice, (evening, bed), trip, (0.8, 0.5), 0.07, out);
        }
        Habit::NewParent => {
            visits(dice, start, start + 24.0 * HOUR, (0.5, 2.6), 5.0, out);
        }
        Habit::LongWeekend => match day % 7 {
            5 => countdown(dice, (rise, rise + 36.0 * HOUR), trip, (5.0, 4.0), 0.1, out),
            6 => {}
            _ => visits(dice, rise, bed, (0.7, 5.0), 6.0, out),
        },
        Habit::OfficeCalendar => {
            if day % 7 < 5 {
                for hour in 8..18 {
                    out.push(start + f64::from(hour) * HOUR + dice.skewed(3.0, 2.0));
                }
            }
            visits(dice, start + 18.5 * HOUR, bed, (0.5, 2.0), 6.0, out);
        }
        Habit::SameTimeEveryDay => {
            for hour in [7.0, 12.5, 18.0, 22.5] {
                let mut at = start + hour * HOUR + dice.skewed(20.0, 15.0);
                for _ in 0..6 {
                    out.push(at);
                    at += dice.between(4.0, 15.0);
                }
            }
        }
        Habit::ListOfTargets => {
            for hour in [8.0, 20.0] {
                let mut at = start + (hour + dice.between(0.0, 2.0)) * HOUR;
                for _ in 0..80 {
                    out.push(at);
                    at += dice.skewed(3.0, 1.0);
                }
            }
        }
        _ => visits(dice, rise, bed, (0.7, 5.0), 6.0, out),
    }
}

fn program(habit: Habit, trip: f64, dice: &mut Dice, out: &mut Vec<f64>) {
    let mut at = dice.between(0.0, 3_600.0);
    while at < END {
        let hour = at % DAY as f64 / HOUR;
        let asleep = match habit {
            Habit::NaiveWithNight => hour < 7.0,
            Habit::CarefulBot => hour < 6.0 + 2.0 * dice.next(),
            Habit::CarefulRaider => hour < 18.0,
            _ => false,
        };
        if !asleep {
            out.push(at);
        }
        at += match habit {
            Habit::NaiveBot | Habit::NaiveWithNight => 600.0 + dice.between(0.05, 0.9),
            Habit::NaiveRaider => {
                for fleet in 1..5 {
                    out.push(at + f64::from(fleet) * dice.between(0.3, 1.2));
                }
                3_600.0 + dice.between(0.05, 0.9)
            }
            Habit::RandomBot => dice.between(300.0, 1_800.0),
            Habit::RandomRaider => trip + dice.between(1.0, 30.0),
            Habit::CarefulBot if dice.chance(0.05) => dice.between(1.0, 3.0) * HOUR,
            Habit::CarefulBot => dice.between(300.0, 2_400.0),
            _ => trip + dice.skewed(5.0, 4.0),
        };
    }
}

fn act(habit: Habit, dice: &mut Dice) -> (Vec<i64>, Vec<(i64, i64)>) {
    let mut out = Vec::new();
    let mut calls = Vec::new();
    let trips = (
        dice.between(300.0, 1_500.0).round(),
        dice.between(600.0, 2_400.0).round(),
    );
    if Habit::PROGRAMS.contains(&habit) {
        program(habit, trips.0, dice, &mut out);
    } else if habit == Habit::AlarmClock {
        let mut at = 0.0;
        while at < END {
            out.push(at);
            // Now and then the alarm goes unheard.
            at += 2.0 * HOUR + trips.1 + dice.skewed(120.0, 200.0);
            if dice.chance(0.05) {
                at += dice.between(1.0, 6.0) * HOUR;
            }
        }
    } else {
        for day in 0..DAYS {
            honest_day(habit, day, trips, dice, &mut out);
        }
    }
    if habit == Habit::AgentByMcp {
        for step in 0..DAYS * DAY / 900 {
            out.push((step * 900) as f64 + 1.0);
            calls.push((step * 900, step * 900 + 2));
        }
    }
    let end = (DAYS + 1) * DAY;
    let times = out.into_iter().map(|at| (at.max(0.0) as i64).min(end));
    (times.collect(), calls)
}

fn population(seed: u64, habits: &[Habit], each: usize) -> World<Habit> {
    let mut dice = Dice(seed);
    let players = (0..each * habits.len())
        .map(|index| {
            let habit = habits[index % habits.len()];
            let mut player = Player::new(habit, 5_000);
            (player.actions, player.agent_calls) = act(habit, &mut dice);
            player
        })
        .collect();
    World {
        days: DAYS,
        players,
        treasuries: Vec::new(),
    }
}

#[test]
fn nobody_is_banned_for_an_unusual_life() {
    let world = population(0x5ca1_ab1e_0ddf_e110, &Habit::HONEST, 800);
    let (_, honest, _) = table(&world, |_| false);
    assert_eq!(honest.players, 11_200);
    assert_eq!(honest.banned, 0);
    assert!(
        honest.with_case * 200 < honest.players,
        "{} of {} honest players have a case",
        honest.with_case,
        honest.players
    );
}

/// The hardest case: two people relieve each other at the same countdown and
/// never pause. Staff may see them. No machine bans them.
#[test]
fn two_people_who_never_pause_are_left_to_staff() {
    let mut dice = Dice(0xdead_10cc_1234_4321);
    for (trips, reaction, miss) in [
        ((300.0, 1_500.0), (1.5, 0.7), 0.01),
        // Within a third of a second, and one time in 25 it goes wrong.
        ((3_500.0, 3_700.0), (0.6, 0.3), 0.04),
        ((600.0, 1_200.0), (0.6, 0.3), 0.04),
    ] {
        let players = (0..1_000)
            .map(|_| {
                let mut player = Player::new(Habit::TwoPeople, 5_000);
                let trip = dice.between(trips.0, trips.1).round();
                let mut out = Vec::new();
                countdown(&mut dice, (0.0, END), trip, reaction, miss, &mut out);
                player.actions = out.into_iter().map(|at| at as i64).collect();
                player
            })
            .collect();
        let world = World {
            days: DAYS,
            players,
            treasuries: Vec::new(),
        };
        let (_, honest, _) = table(&world, |_| false);
        assert_eq!((honest.players, honest.banned), (1_000, 0));
        let nearly = common::findings(&world)
            .iter()
            .filter(|found| found.iter().any(|found| found.may_be_strong))
            .count();
        println!("one of the three findings that a ban needs: {nearly} of 1000");
    }
}

#[test]
fn programs_are_still_found() {
    let world = population(0xb07_5eed_0000_0077, &Habit::PROGRAMS, 300);
    let (rows, _, _) = table(&world, |_| true);
    for (habit, row) in &rows {
        println!(
            "{habit:?}: of {} programs {} banned, {} only a case, {} only a note, {} missed",
            row.players,
            row.banned,
            row.with_case - row.banned,
            row.noted - row.with_case,
            row.players - row.noted,
        );
    }
    let naive = rows[&Habit::NaiveBot];
    assert!(naive.banned * 100 >= naive.players * 95);
    for habit in [
        Habit::NaiveRaider,
        Habit::NaiveWithNight,
        Habit::RandomBot,
        Habit::RandomRaider,
    ] {
        assert!(
            rows[&habit].with_case * 100 >= rows[&habit].players * 95,
            "{habit:?}"
        );
    }
    for habit in &Habit::PROGRAMS[1..] {
        assert_eq!(rows[habit].banned, 0, "{habit:?} could be a person");
    }
}
