//! Twelve habits of attentive players, two weeks each. Before they were written
//! down, relaunching when the countdown on the page ends was enough for a ban
//! without a person: 23 of 25 such players were banned.
//!
//! `cargo test -p game-antiabuse --test habits -- --nocapture` prints the table.

mod common;

use common::{table, Dice, Player, World, DAY};

const DAYS: i64 = 14;
const EACH: usize = 500;
/// Of the value that the mines of a small account make, about this is metal.
const METAL: f64 = 0.45;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Habit {
    Casual,
    /// Sends the fleet again when the countdown ends, 3 seconds later on average.
    TimerQuick,
    /// The same, 8 seconds later.
    TimerNormal,
    TimerSlow,
    /// Six fleets one after the other whenever the last ones are back.
    ManySlots,
    HourlyAlarm,
    /// Up every three hours, also at night.
    AlarmNights,
    HardlySleeps,
    /// Sends everything away in the morning and in the evening.
    FleetSaver,
    /// Lends one or two days of metal and gets it back after ten days.
    Lender,
    /// A present for the child every two to four days.
    Presents,
    /// Three days of metal, once, after an attack.
    Helper,
}

const ALL: [Habit; 12] = [
    Habit::Casual,
    Habit::TimerQuick,
    Habit::TimerNormal,
    Habit::TimerSlow,
    Habit::ManySlots,
    Habit::HourlyAlarm,
    Habit::AlarmNights,
    Habit::HardlySleeps,
    Habit::FleetSaver,
    Habit::Lender,
    Habit::Presents,
    Habit::Helper,
];

/// Every day from about 18:00 for some hours.
fn evenings(dice: &mut Dice, hours: f64, mut pause: impl FnMut(&mut Dice) -> f64) -> Vec<f64> {
    let mut out = Vec::new();
    for day in 0..DAYS {
        let mut at = (day * DAY) as f64 + 18.0 * 3_600.0 + dice.between(-3_600.0, 3_600.0);
        let end = at + hours * 3_600.0 * dice.between(0.7, 1.2);
        while at < end {
            out.push(at);
            at += pause(dice);
        }
    }
    out
}

fn act(habit: Habit, dice: &mut Dice) -> Vec<i64> {
    let trip = dice.between(480.0, 900.0).round();
    let long_trip = dice.between(1_200.0, 2_400.0).round();
    let mut out: Vec<f64> = Vec::new();
    match habit {
        Habit::TimerQuick => out = evenings(dice, 3.5, |dice| trip + dice.skewed(3.0, 1.5)),
        Habit::TimerNormal => out = evenings(dice, 3.5, |dice| trip + dice.skewed(8.0, 5.0)),
        Habit::TimerSlow => out = evenings(dice, 3.5, |dice| trip + dice.skewed(40.0, 30.0)),
        Habit::ManySlots => {
            for start in evenings(dice, 4.0, |dice| long_trip + dice.skewed(4.0, 2.0)) {
                let mut at = start;
                for _ in 0..6 {
                    out.push(at);
                    at += dice.between(3.0, 9.0);
                }
            }
        }
        Habit::HourlyAlarm => {
            for day in 0..DAYS {
                for hour in 8..23 {
                    out.push((day * DAY + hour * 3_600) as f64 + dice.skewed(35.0, 20.0));
                }
            }
        }
        Habit::AlarmNights => {
            for hour in (0..DAYS * 24).step_by(3) {
                for click in 0..3 {
                    let click = f64::from(click) * dice.between(20.0, 90.0);
                    out.push((hour * 3_600) as f64 + dice.skewed(60.0, 40.0) + click);
                }
            }
        }
        Habit::HardlySleeps => {
            let mut at = 0.0;
            while at < (DAYS * DAY) as f64 {
                out.push(at);
                at += 2_400.0 * (0.7 * dice.around(0.0, 1.0)).exp();
            }
        }
        Habit::FleetSaver => {
            for day in 0..DAYS {
                for hour in [7, 22] {
                    let mut at = (day * DAY + hour * 3_600) as f64 + dice.between(-900.0, 900.0);
                    for _ in 0..14 {
                        out.push(at);
                        at += dice.between(2.0, 9.0);
                    }
                }
            }
        }
        Habit::Casual | Habit::Lender | Habit::Presents | Habit::Helper => {
            for day in 0..DAYS {
                for _ in 0..3 {
                    let mut at = (day * DAY) as f64 + dice.between(7.0, 23.0) * 3_600.0;
                    for _ in 0..8 {
                        out.push(at);
                        at += 90.0 * dice.around(0.0, 1.0).exp();
                    }
                }
            }
        }
    }
    out.into_iter().map(|at| at.max(0.0) as i64).collect()
}

fn population(seed: u64) -> World<Habit> {
    let mut dice = Dice(seed);
    let mut players: Vec<Player<Habit>> = Vec::new();
    for index in 0..EACH * ALL.len() {
        let habit = ALL[index % ALL.len()];
        let mut player = Player::new(habit, 5_000);
        player.actions = act(habit, &mut dice);
        players.push(player);
    }
    for index in 0..EACH * ALL.len() {
        // The partner is a casual player of the same strength.
        let partner = index - index % ALL.len();
        let day_of_metal = players[index].production as f64 * METAL;
        let mut give = |from: usize, to: usize, day: f64, days_of_metal: f64| {
            let at = (day * DAY as f64) as i64;
            let value = (day_of_metal * days_of_metal) as i64;
            players[from].sent.push((at, to, value));
        };
        match ALL[index % ALL.len()] {
            Habit::Lender => {
                let (day, lent) = (dice.between(0.2, 1.5), dice.between(0.8, 2.0));
                give(index, partner, day, lent);
                give(partner, index, day + dice.between(9.0, 11.5), lent);
            }
            Habit::Presents => {
                let mut day = dice.between(0.0, 2.0);
                let present = dice.between(0.5, 0.9);
                while day < DAYS as f64 - 0.5 {
                    give(index, partner, day, present);
                    day += dice.between(2.0, 4.0);
                }
            }
            Habit::Helper => give(index, partner, dice.between(1.0, 12.0), 3.0),
            _ => {}
        }
    }
    World {
        days: DAYS,
        players,
        treasuries: Vec::new(),
    }
}

#[test]
fn attentive_players_are_left_alone() {
    let (_, honest, _) = table(&population(0x0dd_ba11_c0de_0f06), |_| false);
    assert_eq!(honest.players, 6_000);
    assert_eq!(honest.banned, 0, "nobody is banned for being quick");
    assert!(
        honest.with_case * 200 < honest.players,
        "{} of {} honest players have a case",
        honest.with_case,
        honest.players
    );
}
