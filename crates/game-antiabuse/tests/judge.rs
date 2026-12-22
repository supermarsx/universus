//! What the defaults are worth: six weeks of play with seeds and habits that
//! they were not tuned on. Do not tune on this one. Whoever changes a default
//! uses `play.rs`, and then looks here.
//!
//! The habits are inventions all the same, so this is no measurement.
//!
//! `cargo test -p game-antiabuse --test judge -- --nocapture` prints the table.

mod common;

use common::{table, Dice, Player, World, DAY};

const DAYS: i64 = 42;
const ALLIANCE: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Habit {
    Casual,
    /// Two friends who now and then trade at a price that suits one of them.
    LopsidedFriends,
    /// Back after three weeks, and stronger friends send resources.
    Returning,
    /// Gives a day or two of production to a member who was attacked, directly
    /// or through the treasury.
    AllianceHelper,
    /// The member who was attacked and is fed.
    Attacked,
    /// Leads an alliance and takes from its treasury to build for all.
    Treasurer,
    /// Works at night in some weeks and by day in others.
    NightShift,
    /// Queues a lot at once and is then away for one to three days.
    LongAbsence,
    /// Sends the same expedition again whenever it is back, all evening.
    FleetLooper,
    /// Plays by an alarm that rings every hour of the day.
    AlarmSetter,
    /// Two people who take turns with one account, almost around the clock.
    SharedByCouple,
    /// Feeds a stronger account with transports.
    SlowPusher,
    /// The same through a treasury of two.
    TreasuryPusher,
    /// A program that acts every ten minutes to the second, with a night.
    ScriptWithNight,
    /// A program that waits a random time, day and night.
    RandomScript,
}

impl Habit {
    const fn cheats(self) -> bool {
        matches!(
            self,
            Self::SlowPusher | Self::TreasuryPusher | Self::ScriptWithNight | Self::RandomScript
        )
    }
}

fn hours(value: f64) -> i64 {
    (value * 3_600.0) as i64
}

/// Sessions of a few clicks between two hours of a day.
fn sessions(dice: &mut Dice, day: i64, from: f64, to: f64, pause: (f64, f64), out: &mut Vec<i64>) {
    let mut hour = from + dice.between(0.0, pause.0);
    while hour < to {
        let mut at = day * DAY + hours(hour);
        for _ in 0..dice.between(1.0, 7.0) as i64 {
            out.push(at);
            at += dice.between(5.0, 60.0) as i64;
        }
        hour += dice.between(pause.0, pause.1);
    }
}

fn act(habit: Habit, dice: &mut Dice) -> Vec<i64> {
    let mut out = Vec::new();
    let mut away_until = 0;
    let alarm = dice.between(0.0, 3_000.0) as i64;
    let trip = dice.between(1_500.0, 5_400.0);
    for day in 0..DAYS {
        let rise = dice.around(7.5, 0.7);
        match habit {
            Habit::Returning if day < 21 => {}
            Habit::NightShift => {
                // On shift there is time to play at night; sleep is in the morning.
                if (day / 7) % 2 == 0 {
                    let up = dice.around(15.0, 1.0);
                    sessions(dice, day, 0.0, 6.5, (0.4, 2.0), &mut out);
                    sessions(dice, day, up, 24.0, (0.7, 3.0), &mut out);
                } else {
                    sessions(dice, day, rise, 23.0, (0.7, 4.0), &mut out);
                }
            }
            Habit::LongAbsence => {
                if day < away_until {
                    continue;
                }
                let mut at = day * DAY + hours(dice.between(8.0, 22.0));
                for _ in 0..dice.between(15.0, 60.0) as i64 {
                    out.push(at);
                    at += dice.between(3.0, 25.0) as i64;
                }
                away_until = day + dice.between(1.0, 4.0) as i64;
            }
            Habit::FleetLooper => {
                sessions(dice, day, rise, 17.0, (1.0, 5.0), &mut out);
                for _ in 0..3 {
                    // Several fleets, each sent again soon after it is back.
                    let mut at = day * DAY + hours(17.0 + dice.next());
                    while at < day * DAY + hours(23.5) {
                        out.push(at);
                        at += (trip + dice.between(3.0, 240.0)) as i64;
                    }
                }
            }
            Habit::AlarmSetter => {
                for hour in 7..23 {
                    let at = day * DAY + hour * 3_600 + alarm;
                    let late = dice.between(4.0, 150.0) as i64;
                    for click in 0..dice.between(1.0, 4.0) as i64 {
                        out.push(at + late + click * dice.between(6.0, 30.0) as i64);
                    }
                }
            }
            Habit::SharedByCouple => {
                sessions(dice, day, 0.0, 24.0, (0.4, 3.5), &mut out);
            }
            Habit::ScriptWithNight => {
                for step in 42..138 {
                    out.push(day * DAY + step * 600 + dice.between(0.0, 2.0) as i64);
                }
            }
            Habit::RandomScript => {
                let mut at = day * DAY;
                while at < (day + 1) * DAY {
                    out.push(at);
                    at += dice.between(240.0, 1_800.0) as i64;
                }
            }
            _ => sessions(dice, day, rise, 23.5, (0.7, 5.0), &mut out),
        }
    }
    out
}

fn population() -> World<Habit> {
    let mut dice = Dice(0x00c0_ffee_d00d_7331);
    let alliances = 200;
    let mut players: Vec<Player<Habit>> = Vec::new();
    for _ in 0..alliances {
        // Alliances of players of about the same strength.
        let strength = dice.between(3.0, 5.0);
        for place in 0..ALLIANCE {
            let habit = match place {
                0 => Habit::Treasurer,
                1 => Habit::Attacked,
                2..=7 => Habit::AllianceHelper,
                8 => Habit::Returning,
                9 | 10 => Habit::LopsidedFriends,
                11 => Habit::NightShift,
                12 => Habit::LongAbsence,
                13 => Habit::FleetLooper,
                14 => Habit::AlarmSetter,
                15 => Habit::SharedByCouple,
                16 => match dice.next() {
                    draw if draw < 0.25 => Habit::SlowPusher,
                    draw if draw < 0.5 => Habit::TreasuryPusher,
                    draw if draw < 0.75 => Habit::ScriptWithNight,
                    _ => Habit::RandomScript,
                },
                _ => Habit::Casual,
            };
            let points = 10_f64.powf(dice.around(strength, 0.25)).max(300.0) as i64;
            let mut player = Player::new(habit, points);
            player.actions = act(habit, &mut dice);
            players.push(player);
        }
    }
    let mut treasuries = Vec::new();
    for alliance in 0..alliances {
        let member = |place: usize| alliance * ALLIANCE + place;
        let mut treasury: Vec<(i64, usize, i64)> = Vec::new();
        let output = |player: &Player<Habit>, dice: &mut Dice, low, high| {
            (player.production as f64 * dice.between(low, high)) as i64
        };
        // Everybody pays something now and then, and the leader spends it.
        for day in 0..DAYS {
            for place in 0..ALLIANCE {
                if dice.chance(0.12) {
                    let at = day * DAY + hours(dice.between(8.0, 23.0));
                    let value = output(&players[member(place)], &mut dice, 0.05, 0.6);
                    treasury.push((at, member(place), value));
                }
            }
            if day % 7 == 6 {
                let paid: i64 = treasury.iter().map(|(_, _, value)| value).sum();
                let share = dice.between(0.3, 0.9);
                let at = day * DAY + hours(23.5);
                treasury.push((at, member(0), -((paid.max(0) as f64 * share) as i64)));
            }
        }
        // One or two attacks, and help on the two days after each.
        for _ in 0..1 + dice.chance(0.5) as i64 {
            let day = dice.between(3.0, DAYS as f64 - 4.0) as i64;
            let through_treasury = dice.chance(0.5);
            let mut pooled = 0;
            for place in 2..8 {
                if !dice.chance(0.7) {
                    continue;
                }
                let at = day * DAY + hours(dice.between(8.0, 40.0));
                let value = output(&players[member(place)], &mut dice, 0.3, 2.0);
                if through_treasury {
                    treasury.push((at, member(place), value));
                    pooled += value;
                } else {
                    players[member(place)].sent.push((at, member(1), value));
                }
            }
            if pooled > 0 {
                treasury.push((day * DAY + hours(41.0), member(1), -pooled));
            }
        }
        // Help for the one who is back.
        for _ in 0..dice.between(2.0, 7.0) as i64 {
            let helper = member(2 + (dice.next() * 6.0) as usize);
            let at = 21 * DAY + hours(dice.between(8.0, 200.0));
            let value = output(&players[helper], &mut dice, 0.2, 1.5);
            players[helper].sent.push((at, member(8), value));
        }
        // A bargain among friends about once a week, among fair trades.
        for day in 0..DAYS {
            for (one, two) in [(9, 10), (10, 9)] {
                if dice.chance(0.2) {
                    let at = day * DAY + hours(dice.between(8.0, 23.0));
                    let given = output(&players[member(one)], &mut dice, 0.2, 1.2);
                    let factor = if dice.chance(0.35) {
                        dice.between(0.5, 0.8)
                    } else {
                        dice.around(1.0, 0.1).clamp(0.5, 2.0)
                    };
                    let received = (given as f64 * factor) as i64;
                    players[member(one)]
                        .trades
                        .push((at, member(two), given, received));
                }
            }
        }
        // The cheats of this alliance feed its leader, who is stronger.
        let cheat = member(16);
        if matches!(
            players[cheat].habit,
            Habit::SlowPusher | Habit::TreasuryPusher
        ) {
            players[cheat].points = players[cheat].points.max(1_500);
            let direct = players[cheat].habit == Habit::SlowPusher;
            // The account that is fed belongs to the same person.
            let points = players[cheat].points * 3;
            let main = players.len();
            let habit = players[cheat].habit;
            let mut fed = Player::new(habit, points);
            fed.actions = act(Habit::Casual, &mut dice);
            players.push(fed);
            let mut pair = Vec::new();
            for day in 0..DAYS {
                if !dice.chance(0.6) {
                    continue;
                }
                let at = day * DAY + hours(dice.between(8.0, 22.0));
                let value = output(&players[cheat], &mut dice, 0.6, 1.4);
                if direct {
                    players[cheat].sent.push((at, main, value));
                } else {
                    pair.push((at, cheat, value));
                    pair.push((at + hours(dice.between(0.5, 30.0)), main, -value));
                }
            }
            if !direct {
                treasuries.push(pair);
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
fn what_the_defaults_do_to_play_they_were_not_tuned_on() {
    let (_, honest, _) = table(&population(), Habit::cheats);
    assert_eq!(honest.banned, 0, "an honest player is banned by a machine");
    assert!(
        honest.with_case * 200 < honest.players,
        "too many cases for staff"
    );
}
