//! What the defaults ask of staff: twenty universes of 1,000 players in eight
//! weeks, with seeds and habits that no default was tuned on. Do not tune on
//! this one either; `play.rs` is there for that.
//!
//! The habits and their shares are inventions, so this is no measurement.
//!
//! `cargo test -p game-antiabuse --test third -- --nocapture` prints the table.

mod common;

use common::{table, Dice, Player, World, DAY};

const DAYS: i64 = 56;
const UNIVERSE: usize = 1_000;
const UNIVERSES: usize = 20;
const ALLIANCE: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Habit {
    Casual,
    /// Sends starter packs to newcomers, several a week.
    Mentor,
    /// Two friends who send each other what the other lacks, never even.
    Friends,
    /// Sends the leader a share of the week's production every weekend.
    PaysTribute,
    /// For one week the alliance feeds one attacker, nearly every day.
    WarEffort,
    /// Gives everything to a friend in two days and stops.
    Quitter,
    /// Sells to one steady customer below the price, a few times a week.
    CheapSeller,
    /// Up every few hours for three weeks, with a baby.
    NewParent,
    /// Plays twenty hours a day for five days.
    Holiday,
    /// Looks in at the same minutes every working day.
    Commuter,
    /// Takes from the treasury what an officer needs for the alliance.
    Officer,
    /// Feeds a stronger account nearly every day.
    DailyFeeder,
    /// The same with everything on the weekend.
    WeekendFeeder,
    /// One of four accounts that take turns at it.
    TurnTaker,
    /// Sells its production at half the price to one account.
    TradeFunnel,
    /// A program that runs in the evening, every twenty minutes.
    EveningMacro,
    /// A program with random pauses and a night of five hours.
    CarefulBot,
}

impl Habit {
    const fn cheats(self) -> bool {
        matches!(
            self,
            Self::DailyFeeder
                | Self::WeekendFeeder
                | Self::TurnTaker
                | Self::TradeFunnel
                | Self::EveningMacro
                | Self::CarefulBot
        )
    }

    /// Of 1,000 players 25 cheat.
    const fn of(place: usize) -> Self {
        match place {
            0..=14 => Self::Mentor,
            15..=74 => Self::Friends,
            75..=174 => Self::PaysTribute,
            175..=214 => Self::WarEffort,
            215..=229 => Self::Quitter,
            230..=249 => Self::CheapSeller,
            250..=264 => Self::NewParent,
            265..=284 => Self::Holiday,
            285..=344 => Self::Commuter,
            345..=384 => Self::Officer,
            385..=388 => Self::DailyFeeder,
            389..=392 => Self::WeekendFeeder,
            393..=396 => Self::TurnTaker,
            397..=400 => Self::TradeFunnel,
            401..=404 => Self::EveningMacro,
            405..=409 => Self::CarefulBot,
            _ => Self::Casual,
        }
    }
}

fn moment(dice: &mut Dice, day: i64, from: f64, to: f64) -> i64 {
    day * DAY + (dice.between(from, to) * 3_600.0) as i64
}

fn act(habit: Habit, dice: &mut Dice) -> Vec<i64> {
    let mut out = Vec::new();
    let special = dice.between(3.0, 30.0) as i64;
    for day in 0..DAYS {
        let (from, to, short, long) = match habit {
            Habit::NewParent if (special..special + 21).contains(&day) => (0.0, 24.0, 1.0, 4.5),
            Habit::Holiday if (special..special + 5).contains(&day) => (4.0, 24.0, 0.1, 1.0),
            _ => (dice.around(7.5, 0.8), 23.2, 0.8, 6.0),
        };
        match habit {
            Habit::Commuter if day % 7 < 5 => {
                for hour in [7.5, 8.0, 12.25, 17.0, 17.5, 21.0] {
                    let start = moment(dice, day, hour, hour + 0.06);
                    out.extend((0..4).map(|click| start + click * 17));
                }
            }
            Habit::EveningMacro => {
                for step in 0..15 {
                    let late = dice.between(0.0, 2.0) as i64;
                    out.push(day * DAY + 18 * 3_600 + step * 1_200 + late);
                }
            }
            Habit::CarefulBot => {
                let mut at = moment(dice, day, 5.5, 6.0);
                while at < (day + 1) * DAY + 1_800 {
                    out.push(at);
                    at += dice.between(300.0, 2_400.0) as i64;
                }
            }
            _ => {
                let mut hour = from + dice.between(0.0, short);
                while hour < to {
                    let start = day * DAY + (hour * 3_600.0) as i64;
                    let mut at = start;
                    for _ in 0..dice.between(1.0, 8.0) as i64 {
                        out.push(at);
                        at += dice.between(4.0, 90.0) as i64;
                    }
                    hour += dice.between(short, long);
                }
            }
        }
    }
    out
}

fn population() -> World<Habit> {
    let mut dice = Dice(0x7e57_ab1e_0dd5_eed3);
    let mut players: Vec<Player<Habit>> = Vec::new();
    for index in 0..UNIVERSE * UNIVERSES {
        let habit = Habit::of(index % UNIVERSE);
        let points = 10_f64.powf(dice.around(3.9, 0.6)).clamp(200.0, 2e6) as i64;
        let mut player = Player::new(habit, points);
        if habit.cheats() {
            player = Player::new(habit, points.max(1_200));
        }
        player.actions = act(habit, &mut dice);
        players.push(player);
    }
    for index in 0..players.len() {
        let universe = index / UNIVERSE * UNIVERSE;
        let (habit, production) = (players[index].habit, players[index].production as f64);
        // Among the casual players, so that every partner is an ordinary one.
        let partner = universe + 410 + (dice.next() * 590.0) as usize;
        let above = |players: &mut Vec<Player<Habit>>, partner: usize| {
            if players[partner].points <= players[index].points {
                players[partner].points = players[index].points * 2;
            }
        };
        let start = dice.between(5.0, 45.0) as i64;
        for day in 0..DAYS {
            let at = moment(&mut dice, day, 8.0, 23.0);
            let mut send = |players: &mut Vec<Player<Habit>>, to: usize, low: f64, high: f64| {
                let value = (production * dice.between(low, high)) as i64;
                players[index].sent.push((at, to, value));
            };
            match habit {
                Habit::Mentor if day % 2 == 0 => {
                    let to = universe + 410 + (index * 31 + day as usize / 14 * 7) % 590;
                    send(&mut players, to, 0.1, 1.0);
                }
                // The neighbour is the friend.
                Habit::Friends if (day * 7 + index as i64 * 5) % 11 < 2 => {
                    send(&mut players, index ^ 1, 0.1, 1.5);
                }
                Habit::PaysTribute if day % 7 == 6 => {
                    let leader = universe + 410 + (index % UNIVERSE) / ALLIANCE;
                    above(&mut players, leader);
                    send(&mut players, leader, 0.3, 1.5);
                }
                Habit::WarEffort if (start..start + 7).contains(&day) && day % 4 != 3 => {
                    let fighter = universe + 420 + (index % UNIVERSE) / ALLIANCE;
                    send(&mut players, fighter, 0.3, 1.5);
                }
                Habit::Quitter if day == start || day == start + 1 => {
                    for _ in 0..3 {
                        send(&mut players, partner, 0.5, 4.0);
                    }
                }
                Habit::DailyFeeder if day % 7 != 3 => {
                    above(&mut players, partner);
                    send(&mut players, partner, 0.6, 1.0);
                }
                Habit::WeekendFeeder if day % 7 > 4 => {
                    above(&mut players, partner);
                    send(&mut players, partner, 2.0, 3.5);
                }
                Habit::TurnTaker if day % 4 == index as i64 % 4 => {
                    // The same one for all four.
                    let main = universe + 999;
                    above(&mut players, main);
                    send(&mut players, main, 2.0, 4.0);
                }
                Habit::CheapSeller | Habit::TradeFunnel => {
                    let (often, low, high) = if habit == Habit::CheapSeller {
                        (0.4, 0.65, 1.0)
                    } else {
                        (0.9, 0.5, 0.6)
                    };
                    if dice.chance(often) {
                        let given = production * dice.between(0.3, 0.9);
                        let got = given * dice.between(low, high);
                        let trade = (at, partner, given as i64, got as i64);
                        players[index].trades.push(trade);
                    }
                }
                _ => {
                    // What everybody does now and then.
                    if dice.chance(0.015) {
                        let value = (production * dice.between(0.1, 1.5)) as i64;
                        players[index].sent.push((at, partner, value));
                    }
                }
            }
        }
    }
    let mut treasuries = Vec::new();
    for alliance in 0..players.len() / ALLIANCE {
        // Members are taken from all habits.
        let step = UNIVERSE / ALLIANCE;
        let first = alliance / step * UNIVERSE + alliance % step;
        let members: Vec<usize> = (0..ALLIANCE).map(|place| first + place * step).collect();
        let officer = alliance / step * UNIVERSE + 345 + alliance % step;
        let mut treasury = Vec::new();
        for day in 0..DAYS {
            let mut paid = 0;
            for member in &members {
                if dice.chance(0.15) {
                    let value = players[*member].production as f64 * dice.between(0.05, 0.8);
                    treasury.push((moment(&mut dice, day, 8.0, 20.0), *member, value as i64));
                    paid += value as i64;
                }
            }
            if dice.chance(0.3) {
                let part = (paid as f64 * dice.between(0.5, 3.0)) as i64;
                treasury.push((moment(&mut dice, day, 20.0, 23.0), officer, -part));
            }
        }
        treasuries.push(treasury);
    }
    World {
        days: DAYS,
        players,
        treasuries,
    }
}

#[test]
fn what_the_defaults_ask_of_staff() {
    let (_, honest, _) = table(&population(), Habit::cheats);
    assert_eq!(honest.banned, 0, "an honest player is banned by a machine");
    assert!(
        honest.with_case * 200 < honest.players,
        "too many cases for staff"
    );
}
