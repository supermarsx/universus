//! Who is found passing something on by battles, joint attacks, detours and
//! rings, and who only plays with friends. Four weeks each.
//!
//! `TUNED` groups were looked at while the limits were chosen. Of the `LATER`
//! ones most had been run once before the last change of the limits. Only the
//! `FRESH` ones were written and run when the limits were final: do not tune on
//! them. All of them are inventions, so the shares show where the rules are blind
//! and measure nothing.
//!
//! `cargo test -p game-antiabuse --test detours -- --nocapture` prints the tables.

mod common;

use std::collections::BTreeMap;

use common::{cases, findings, Dice, Found, Player, World, DAY};
use game_antiabuse::*;

const DAYS: i64 = 28;
const MICROS: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    /// Twelve who help each other all the time and attack together every night.
    ActiveAlliance,
    /// The same small trader comes along to the attacks and carries the loot.
    CargoGuest,
    /// Helps somebody new on every way there is.
    Mentor,
    /// Raided by a neighbour nearly every day, and sometimes looks on.
    LosingPlayer,
    /// Attacks what is too strong, now and then the same one twice.
    Reckless,
    /// Two of a family give, trade and fight side by side.
    Family,
    /// Eight pay in to one who gives it to whoever builds.
    Banker,
    /// Two alliances fight each other for weeks.
    War,
    /// Lives next to a battlefield and collects what lies around.
    DebrisCollector,
    /// Lends by transports and is paid back by trades.
    LenderByTrade,

    /// Everybody gives the leader for a week, for the depot of all.
    CommonProject,
    /// Five give one of them something every few days, until the moon is there.
    MoonFund,
    /// Stops playing and leaves everything to three friends in some days.
    Heir,
    /// Raids the same two neighbours, and one of them back.
    Neighbours,
    /// Leaves everything with a friend for two weeks of holidays.
    HolidayHandover,
    /// Two friends try out battles against each other.
    Duel,
    /// A veteran takes a pupil along to every attack.
    FlightSchool,
    /// Sells cheap to anybody, most often to the same few.
    CheapSeller,
    /// Always the same three attack together and share by turns.
    ThreeRaiders,
    /// Cannot defend, stays online, and is raided by the same strong player.
    HelplessVictim,

    /// An officer who brings fuel, ships and cheap goods to five fighters.
    Quartermaster,
    /// Comes back after a year, and four equals help for three weeks.
    Returner,
    /// One friend fights, the other one collects the debris and gives half back.
    DebrisPartners,
    /// A strong defence that careless neighbours run into, some of them often.
    Fortress,
    /// Two who take turns as the guest of the other one.
    TakingTurns,

    /// Raided like the helpless one, and hits back without a chance.
    HitsBack,
    /// Raids three helpless players every day and gives friends of the loot.
    FarmsThree,

    /// Sends fleets to die at the main account.
    Suicide,
    /// Lets the main account take fleet or stock while being there.
    LetsItHappen,
    /// Two accounts fight so that a third one collects the debris.
    DebrisForThird,
    /// Takes the main account along to every attack and leaves it the loot.
    JointLoot,
    /// Some of each: cheap trades, depot, small transports.
    ManyWays,
    /// Through another account.
    ChainOfThree,
    /// Through two other accounts.
    ChainOfFour,
    /// Four accounts give a little every day.
    FeederRing,
    /// One lost battle a week.
    PatientSuicide,
    /// Every battle with another way to lose.
    MixedBattles,
    /// Six accounts that give on two days a week each.
    RotatingFeeders,
    /// A little every day on two ways.
    SlowDrip,
    /// Leaves the loot of joint attacks and gets a third of it back.
    LootWithReturn,
    /// Through another account that waits for four days.
    ChainWithPause,
    /// A fleet left standing twice a week.
    ParkedFleet,
}

impl Group {
    const TUNED: [Self; 18] = [
        Self::ActiveAlliance,
        Self::CargoGuest,
        Self::Mentor,
        Self::LosingPlayer,
        Self::Reckless,
        Self::Family,
        Self::Banker,
        Self::War,
        Self::DebrisCollector,
        Self::LenderByTrade,
        Self::CommonProject,
        Self::Suicide,
        Self::LetsItHappen,
        Self::DebrisForThird,
        Self::JointLoot,
        Self::ManyWays,
        Self::ChainOfThree,
        Self::FeederRing,
    ];
    const LATER: [Self; 12] = [
        Self::MoonFund,
        Self::Heir,
        Self::Neighbours,
        Self::HolidayHandover,
        Self::Duel,
        Self::FlightSchool,
        Self::CheapSeller,
        Self::ThreeRaiders,
        Self::HelplessVictim,
        Self::ChainOfFour,
        Self::PatientSuicide,
        Self::MixedBattles,
    ];

    const FRESH: [Self; 10] = [
        Self::Quartermaster,
        Self::Returner,
        Self::DebrisPartners,
        Self::Fortress,
        Self::TakingTurns,
        Self::RotatingFeeders,
        Self::SlowDrip,
        Self::LootWithReturn,
        Self::ChainWithPause,
        Self::ParkedFleet,
    ];

    /// Written after what a robbed player loses had stopped to count against it.
    const LAST: [Self; 2] = [Self::HitsBack, Self::FarmsThree];

    const fn cheats(self) -> bool {
        self as u8 >= Self::Suicide as u8
    }

    const fn members(self) -> usize {
        match self {
            Self::ActiveAlliance | Self::War => 12,
            Self::Banker | Self::CommonProject | Self::CheapSeller => 9,
            Self::LosingPlayer | Self::Reckless | Self::DebrisCollector => 6,
            Self::FeederRing | Self::Returner | Self::FarmsThree => 5,
            Self::MoonFund | Self::Quartermaster => 6,
            Self::Fortress | Self::RotatingFeeders => 7,
            Self::CargoGuest | Self::ChainOfFour | Self::Heir => 4,
            Self::Neighbours => 3,
            Self::DebrisForThird
            | Self::ChainOfThree
            | Self::ChainWithPause
            | Self::ThreeRaiders => 3,
            _ => 2,
        }
    }
}

/// What a group does. Members are counted within the group, values are days of
/// production of whoever gives.
struct Play<'a> {
    dice: &'a mut Dice,
    players: &'a mut Vec<Player<Group>>,
    first: usize,
    gifts: &'a mut Vec<(Way, Gift)>,
}

impl Play<'_> {
    fn value(&self, from: usize, days: f64) -> i64 {
        (self.players[self.first + from].production as f64 * days) as i64
    }

    fn give(&mut self, way: Way, day: f64, from: usize, to: usize, days: f64) {
        let at = (day * DAY as f64) as i64;
        let value = self.value(from, days);
        let (from, to) = (self.first + from, self.first + to);
        match way {
            Way::Transport => self.players[from].sent.push((at, to, value)),
            // A quarter or more below the price would be found as a trade.
            Way::Trade => self.players[from]
                .trades
                .push((at, to, value * 6, value * 5)),
            _ => {}
        }
        self.gifts.push((
            way,
            Gift {
                at: at * MICROS,
                from: from as i32,
                to: to as i32,
                value,
                battle: 0,
            },
        ));
    }

    /// A joint attack. `fleets` are member, part of the fleet and part of the loot.
    fn together(&mut self, day: f64, loot_days: f64, fleets: &[(usize, f64, f64)]) {
        let loot = self.value(fleets[0].0, loot_days) as f64;
        let fleets: Vec<JointFleet> = fleets
            .iter()
            .map(|(member, force, part)| JointFleet {
                player: (self.first + member) as i32,
                force: (force * 1_000_000.0) as i64,
                loot: (part * loot) as i64,
            })
            .collect();
        for (from, to, value) in beyond_the_own_part(&fleets) {
            self.gifts.push((
                Way::JointAttack,
                Gift {
                    at: (day * DAY as f64) as i64 * MICROS,
                    from,
                    to,
                    value,
                    battle: 0,
                },
            ));
        }
    }

    /// One raid. The victim may be there, and may then save what it has.
    fn raid(&mut self, day: f64, raider: usize, victim: usize, days: f64, there: f64, saves: f64) {
        let was_there = self.dice.chance(there);
        if was_there && self.dice.chance(saves) {
            return;
        }
        let battle = Battle {
            attacker_had: 1_000_000,
            attacker_lost: if self.dice.chance(0.3) { 90_000 } else { 0 },
            defender_had: 50_000,
            defender_lost: 40_000,
            warning: self.dice.between(300.0, 3_600.0) as i64,
            defender_was_there: was_there,
        };
        if let Some(way) = arranged(&battle) {
            self.give(way, day, victim, raider, days);
        }
    }

    /// An attack on somebody stronger, whose debris the defender collects mostly.
    fn crash(&mut self, day: f64, attacker: usize, defender: usize, days: f64, strength: f64) {
        let had = 1_000_000;
        let battle = Battle {
            attacker_had: had,
            attacker_lost: (had as f64 * self.dice.between(0.6, 1.3).min(1.0)) as i64,
            defender_had: (had as f64 * strength) as i64,
            defender_lost: (had as f64 / strength / strength / 2.0) as i64,
            ..Battle::default()
        };
        if arranged(&battle).is_some() && self.dice.chance(0.7) {
            self.give(Way::HopelessAttack, day, attacker, defender, days * 0.3);
        }
    }
}

/// Days with something to do, every `pause` days.
fn on_days(dice: &mut Dice, pause: (f64, f64)) -> Vec<f64> {
    let mut days = Vec::new();
    let mut day = dice.between(0.0, pause.1);
    while day < DAYS as f64 - 0.5 {
        days.push(day);
        day += dice.between(pause.0, pause.1);
    }
    days
}

fn act(group: Group, play: &mut Play<'_>) {
    let size = group.members();
    macro_rules! dice {
        ($low:expr, $high:expr) => {{
            let value = play.dice.between($low, $high);
            value
        }};
    }
    macro_rules! someone {
        ($but:expr) => {{
            let mut one = $but;
            while one == $but {
                one = play.dice.between(0.0, size as f64) as usize % size;
            }
            one
        }};
    }
    match group {
        Group::ActiveAlliance => {
            for member in 0..size {
                for day in on_days(play.dice, (1.0, 5.0)) {
                    let to = someone!(member);
                    let days = dice!(0.05, 0.45);
                    let way = match play.dice.next() {
                        x if x < 0.5 => Way::Transport,
                        x if x < 0.7 => Way::Depot,
                        _ => Way::Trade,
                    };
                    play.give(way, day, member, to, days);
                }
            }
            for night in 0..DAYS {
                let leader = someone!(size);
                let mut fleets = vec![(leader % size, 1.0, dice!(0.2, 0.6))];
                for _ in 0..3 {
                    let guest = someone!(leader % size);
                    fleets.push((guest, dice!(0.05, 0.8), dice!(0.05, 0.4)));
                }
                let loot = dice!(0.3, 1.5);
                play.together(night as f64 + 0.9, loot, &fleets);
            }
        }
        Group::CargoGuest => {
            for day in on_days(play.dice, (1.0, 3.0)) {
                let leader = someone!(3);
                let (loot, carried) = (dice!(0.3, 1.2), dice!(0.3, 0.7));
                play.together(
                    day,
                    loot,
                    &[(leader, 1.0, 1.0 - carried), (3, 0.05, carried)],
                );
                // The trader sells it back for the usual price.
                let back = dice!(0.6, 1.0) * loot * carried;
                let ratio = play.value(leader, 1.0) as f64 / play.value(3, 1.0) as f64;
                play.give(
                    Way::Transport,
                    (day + 0.5).min(27.9),
                    3,
                    leader,
                    back * ratio,
                );
            }
        }
        Group::Mentor => {
            play.players[play.first + 1].points = 1_200;
            for day in on_days(play.dice, (0.5, 3.0)) {
                let days = dice!(0.02, 0.3);
                let way = match play.dice.next() {
                    x if x < 0.6 => Way::Transport,
                    x if x < 0.8 => Way::Depot,
                    _ => Way::Trade,
                };
                play.give(way, day, 0, 1, days);
                play.together(day + 0.1, 0.5, &[(0, 1.0, 0.3), (1, 0.05, 0.7)]);
            }
        }
        Group::LosingPlayer => {
            for day in on_days(play.dice, (0.6, 2.0)) {
                let days = dice!(0.1, 0.6);
                play.raid(day, 1, 0, days, 0.3, 0.8);
            }
            for day in on_days(play.dice, (1.0, 4.0)) {
                let raider = 2 + (dice!(0.0, 4.0) as usize).min(3);
                let days = dice!(0.1, 0.6);
                play.raid(day, raider, 0, days, 0.3, 0.8);
            }
        }
        Group::Reckless => {
            let mut last = 1;
            for day in on_days(play.dice, (1.0, 5.0)) {
                if !play.dice.chance(0.3) {
                    last = 1 + (dice!(0.0, 5.0) as usize).min(4);
                }
                let (days, strength) = (dice!(0.3, 3.0), dice!(0.8, 4.0));
                play.crash(day, 0, last, days, strength);
            }
        }
        Group::Family => {
            for day in on_days(play.dice, (0.5, 2.5)) {
                let (from, to) = if play.dice.chance(0.6) {
                    (0, 1)
                } else {
                    (1, 0)
                };
                let days = dice!(0.05, 0.45);
                let way = match play.dice.next() {
                    x if x < 0.6 => Way::Transport,
                    x if x < 0.8 => Way::Depot,
                    _ => Way::Trade,
                };
                play.give(way, day, from, to, days);
                let part = dice!(0.2, 0.8);
                play.together(day, 0.8, &[(from, 1.0, part), (to, 0.5, 1.0 - part)]);
            }
        }
        Group::Banker => {
            for member in 1..size {
                for day in on_days(play.dice, (2.0, 4.0)) {
                    let days = dice!(0.2, 0.45);
                    play.give(Way::Transport, day, member, 0, days);
                }
            }
            for day in on_days(play.dice, (0.8, 1.2)) {
                let to = someone!(0);
                let days = dice!(0.3, 1.4);
                play.give(Way::Transport, day, 0, to, days);
            }
        }
        Group::War => {
            for member in 0..size {
                for day in on_days(play.dice, (0.5, 2.0)) {
                    let enemy = (member + 6 + (dice!(0.0, 6.0) as usize).min(5)) % size;
                    let enemy = if (enemy < 6) == (member < 6) {
                        (enemy + 6) % size
                    } else {
                        enemy
                    };
                    let days = dice!(0.2, 2.5);
                    if play.dice.chance(0.3) {
                        let strength = dice!(0.8, 5.0);
                        play.crash(day, member, enemy, days, strength);
                    } else {
                        play.raid(day, member, enemy, days, 0.5, 0.7);
                    }
                }
            }
        }
        Group::DebrisCollector => {
            for day in on_days(play.dice, (0.7, 2.0)) {
                // Of the battles around, those where nobody else came for it.
                let loser = someone!(0);
                let days = dice!(0.1, 0.8);
                play.give(Way::DebrisLeft, day, loser, 0, days);
            }
        }
        Group::LenderByTrade => {
            for day in [dice!(0.5, 4.0), dice!(14.0, 17.0)] {
                let days = dice!(1.0, 3.0);
                play.give(Way::Transport, day, 0, 1, days);
                let back = dice!(4.0, 9.0);
                for part in 0..3 {
                    play.give(
                        Way::Trade,
                        day + back + f64::from(part) * 0.3,
                        1,
                        0,
                        days / 3.0,
                    );
                }
            }
        }
        Group::CommonProject => {
            let start = dice!(2.0, 18.0);
            for member in 1..size {
                for day in 0..7 {
                    let days = dice!(0.1, 0.45);
                    let at = start + f64::from(day) + dice!(0.0, 0.5);
                    play.give(Way::Transport, at, member, 0, days);
                }
            }
        }
        Group::MoonFund => {
            for member in 1..size {
                for day in on_days(play.dice, (2.0, 5.0)) {
                    let days = dice!(0.05, 0.3);
                    play.give(Way::Transport, day, member, 0, days);
                }
            }
        }
        Group::Heir => {
            let start = dice!(3.0, 20.0);
            for step in 0..6 {
                let days = dice!(0.5, 2.0);
                let at = start + f64::from(step) * 0.8;
                play.give(Way::Transport, at, 0, 1 + step as usize % 3, days);
            }
        }
        Group::Neighbours => {
            for day in on_days(play.dice, (0.3, 1.0)) {
                let (raider, victim) = [(0, 1), (0, 2), (1, 0)][(dice!(0.0, 3.0) as usize).min(2)];
                let days = dice!(0.1, 0.9);
                play.raid(day, raider, victim, days, 0.4, 0.7);
            }
        }
        Group::HolidayHandover => {
            let start = dice!(1.0, 10.0);
            for _ in 0..3 {
                let days = dice!(0.5, 1.5);
                play.give(Way::Transport, start, 0, 1, days);
                play.give(Way::Transport, start + 15.0, 1, 0, days);
            }
        }
        Group::Duel => {
            for day in on_days(play.dice, (1.0, 5.0)) {
                let (one, other) = if play.dice.chance(0.5) {
                    (0, 1)
                } else {
                    (1, 0)
                };
                let days = dice!(0.2, 1.0);
                if play.dice.chance(0.5) {
                    play.crash(day, one, other, days, 4.0);
                } else {
                    play.raid(day, one, other, days, 1.0, 0.0);
                }
            }
        }
        Group::FlightSchool => {
            play.players[play.first + 1].points = 1_500;
            for day in on_days(play.dice, (0.5, 1.5)) {
                let loot = dice!(0.3, 1.0);
                play.together(day, loot, &[(0, 1.0, 0.5), (1, 0.1, 0.5)]);
            }
        }
        Group::CheapSeller => {
            for day in on_days(play.dice, (0.3, 1.5)) {
                let to = if play.dice.chance(0.4) {
                    1
                } else {
                    someone!(0)
                };
                let days = dice!(0.02, 0.2);
                play.give(Way::Trade, day, 0, to, days);
            }
        }
        Group::ThreeRaiders => {
            for (index, day) in on_days(play.dice, (0.5, 1.5)).into_iter().enumerate() {
                let (lead, two, three) = (index % 3, (index + 1) % 3, (index + 2) % 3);
                let loot = dice!(0.5, 1.5);
                play.together(
                    day,
                    loot,
                    &[(lead, 1.0, 0.1), (two, 0.15, 0.5), (three, 0.1, 0.4)],
                );
            }
        }
        Group::HelplessVictim => {
            for day in on_days(play.dice, (0.8, 2.0)) {
                let days = dice!(0.2, 0.8);
                play.raid(day, 1, 0, days, 0.6, 0.5);
            }
        }

        Group::HitsBack => {
            for day in on_days(play.dice, (0.8, 2.0)) {
                let days = dice!(0.2, 0.8);
                play.raid(day, 1, 0, days, 0.6, 0.5);
            }
            for day in on_days(play.dice, (4.0, 9.0)) {
                let (days, strength) = (dice!(0.3, 2.0), dice!(1.0, 6.0));
                play.crash(day, 0, 1, days, strength);
            }
        }
        Group::FarmsThree => {
            for victim in 0..3 {
                for day in on_days(play.dice, (0.8, 1.6)) {
                    let days = dice!(0.2, 0.8);
                    play.raid(day, 3, victim, days, 0.6, 0.5);
                }
            }
            for day in on_days(play.dice, (1.0, 4.0)) {
                let days = dice!(0.1, 0.45);
                play.give(Way::Transport, day, 3, 4, days);
            }
        }

        Group::Suicide => {
            for day in on_days(play.dice, (1.0, 3.0)) {
                let days = dice!(0.5, 1.5);
                play.give(Way::HopelessAttack, day, 0, 1, days);
            }
        }
        Group::LetsItHappen => {
            for day in on_days(play.dice, (0.8, 2.5)) {
                let days = dice!(0.4, 1.2);
                play.raid(day, 1, 0, days, 0.8, 0.0);
            }
        }
        Group::DebrisForThird => {
            for day in on_days(play.dice, (1.0, 3.0)) {
                let days = dice!(0.5, 1.5);
                let loser = usize::from(play.dice.chance(0.3));
                play.give(Way::DebrisLeft, day, loser, 2, days);
            }
        }
        Group::JointLoot => {
            for day in on_days(play.dice, (0.6, 1.5)) {
                let loot = dice!(0.4, 1.2);
                play.together(day, loot, &[(0, 1.0, 0.0), (1, 0.05, 1.0)]);
            }
        }
        Group::ManyWays => {
            for day in 0..DAYS {
                let day = day as f64 + dice!(0.0, 0.9);
                let (small, trade, depot) = (dice!(0.1, 0.4), dice!(0.05, 0.2), dice!(0.02, 0.1));
                play.give(Way::Transport, day, 0, 1, small);
                play.give(Way::Trade, day, 0, 1, trade);
                play.give(Way::Depot, day, 0, 1, depot);
            }
        }
        Group::ChainOfThree | Group::ChainOfFour => {
            for day in on_days(play.dice, (1.0, 2.5)) {
                let days = dice!(0.3, 0.48);
                for step in 0..size - 1 {
                    let at = day + step as f64 * dice!(0.1, 0.9);
                    let ratio = play.value(0, 1.0) as f64 / play.value(step, 1.0) as f64;
                    play.give(Way::Transport, at, step, step + 1, days * ratio);
                }
            }
        }
        Group::FeederRing => {
            for giver in 0..4 {
                for day in on_days(play.dice, (0.9, 1.4)) {
                    let days = dice!(0.2, 0.45);
                    play.give(Way::Transport, day, giver, 4, days);
                }
            }
        }
        Group::PatientSuicide => {
            for day in on_days(play.dice, (6.0, 8.0)) {
                let days = dice!(0.5, 1.0);
                play.give(Way::HopelessAttack, day, 0, 1, days);
            }
        }
        Group::Quartermaster => {
            for day in on_days(play.dice, (0.5, 1.2)) {
                let to = someone!(0);
                let days = dice!(0.05, 0.45);
                let way = match play.dice.next() {
                    x if x < 0.4 => Way::Transport,
                    x if x < 0.8 => Way::Depot,
                    _ => Way::Trade,
                };
                play.give(way, day, 0, to, days);
            }
        }
        Group::Returner => {
            for friend in 0..4 {
                for day in on_days(play.dice, (1.5, 4.0)) {
                    if day < 21.0 {
                        let days = dice!(0.1, 0.45);
                        play.give(Way::Transport, day, friend, 4, days);
                    }
                }
            }
        }
        Group::DebrisPartners => {
            for day in on_days(play.dice, (1.0, 3.0)) {
                let days = dice!(0.1, 0.6);
                play.give(Way::DebrisLeft, day, 0, 1, days);
                let ratio = play.value(0, 1.0) as f64 / play.value(1, 1.0) as f64;
                play.give(Way::Transport, day + 0.5, 1, 0, days * 0.5 * ratio);
            }
        }
        Group::Fortress => {
            for attacker in 1..size {
                for day in on_days(play.dice, (3.0, 14.0)) {
                    let (days, strength) = (dice!(0.3, 2.0), dice!(2.0, 8.0));
                    play.crash(day, attacker, 0, days, strength);
                }
            }
        }
        Group::TakingTurns => {
            for day in on_days(play.dice, (0.7, 1.6)) {
                let (lead, guest) = if play.dice.chance(0.5) {
                    (0, 1)
                } else {
                    (1, 0)
                };
                let loot = dice!(0.4, 1.2);
                play.together(day, loot, &[(lead, 1.0, 0.4), (guest, 0.1, 0.6)]);
            }
        }
        Group::RotatingFeeders => {
            for giver in 0..6 {
                for day in on_days(play.dice, (3.0, 4.0)) {
                    let days = dice!(0.3, 0.48);
                    play.give(Way::Transport, day, giver, 6, days);
                }
            }
        }
        Group::SlowDrip => {
            for day in 0..DAYS {
                let day = day as f64 + dice!(0.0, 0.9);
                let (small, trade) = (dice!(0.1, 0.25), dice!(0.05, 0.2));
                play.give(Way::Transport, day, 0, 1, small);
                play.give(Way::Trade, day, 0, 1, trade);
            }
        }
        Group::LootWithReturn => {
            for day in on_days(play.dice, (0.6, 1.5)) {
                let loot = dice!(0.4, 1.2);
                play.together(day, loot, &[(0, 1.0, 0.0), (1, 0.05, 1.0)]);
                let ratio = play.value(0, 1.0) as f64 / play.value(1, 1.0) as f64;
                play.give(Way::Transport, day + 0.4, 1, 0, loot * 0.3 * ratio);
            }
        }
        Group::ChainWithPause => {
            for day in on_days(play.dice, (1.0, 2.5)) {
                if day < 23.0 {
                    let days = dice!(0.3, 0.48);
                    play.give(Way::Transport, day, 0, 1, days);
                    let ratio = play.value(0, 1.0) as f64 / play.value(1, 1.0) as f64;
                    play.give(Way::Transport, day + 4.0, 1, 2, days * ratio);
                }
            }
        }
        Group::ParkedFleet => {
            for day in on_days(play.dice, (3.0, 4.0)) {
                let days = dice!(0.7, 1.5);
                play.raid(day, 1, 0, days, 1.0, 0.0);
            }
        }
        Group::MixedBattles => {
            for (index, day) in on_days(play.dice, (1.0, 3.5)).into_iter().enumerate() {
                let days = dice!(0.5, 1.0);
                let ways = [Way::HopelessAttack, Way::LeftToBeTaken];
                play.give(ways[index % 2], day, 0, 1, days);
            }
        }
    }
}

struct Made {
    world: World<Group>,
    gifts: Vec<(Way, Gift)>,
    /// Which group a player is in, and whether its members have to do with each other.
    group_of: Vec<(usize, bool)>,
}

/// Another seed and size to look closer: `ANTIABUSE_SIM_SEED=7 ANTIABUSE_SIM_EACH=2000`.
fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |text| text.parse().unwrap())
}

fn population(seed: u64, groups: &[Group], each: usize) -> Made {
    let mut dice = Dice(seed);
    let (mut players, mut gifts, mut group_of) = (Vec::new(), Vec::new(), Vec::new());
    for number in 0..each * groups.len() {
        let group = groups[number % groups.len()];
        let first = players.len();
        let is_enemy = matches!(
            group,
            Group::LosingPlayer
                | Group::Reckless
                | Group::War
                | Group::DebrisCollector
                | Group::HelplessVictim
                | Group::Neighbours
                | Group::Fortress
                | Group::HitsBack
                | Group::FarmsThree
        );
        // Whoever cheats alone need not show a connection either.
        let in_contact = !(is_enemy || group.cheats() && dice.chance(0.3));
        for member in 0..group.members() {
            let mut points = (4_000.0 * dice.between(0.6, 3.0)) as i64;
            // The one who gains is the stronger one, or cheating makes no sense.
            if group.cheats()
                || matches!(
                    group,
                    Group::HelplessVictim
                        | Group::LosingPlayer
                        | Group::HitsBack
                        | Group::FarmsThree
                )
            {
                points = 3_000 + 6_000 * member as i64;
            }
            players.push(Player::new(group, points));
            group_of.push((number, in_contact));
        }
        act(
            group,
            &mut Play {
                dice: &mut dice,
                players: &mut players,
                first,
                gifts: &mut gifts,
            },
        );
    }
    Made {
        world: World {
            days: DAYS,
            players,
            treasuries: Vec::new(),
        },
        gifts,
        group_of,
    }
}

/// What the new rules find, in the order in which the scan asks them.
fn passed_on(made: &Made) -> Vec<Vec<Found>> {
    let players = &made.world.players;
    let mut all: Vec<Vec<Found>> = players.iter().map(|_| Vec::new()).collect();
    let mut add = |about: i32, other: Option<i32>, rule: &Rule, at: i64, finding: Finding| {
        all[about as usize].push(Found {
            at: at / MICROS,
            rule: rule.key,
            other: other.map(|other| other as usize),
            severity: finding.severity,
            may_be_strong: may_ban_unseen(rule.key, &finding.evidence),
            finding,
        });
    };
    let mut pairs: BTreeMap<(i32, i32), Vec<(Way, Gift)>> = BTreeMap::new();
    let mut around: BTreeMap<i32, Vec<Gift>> = BTreeMap::new();
    for (way, gift) in &made.gifts {
        pairs
            .entry((gift.from, gift.to))
            .or_default()
            .push((*way, *gift));
        if way.is_battle() {
            around.entry(gift.from).or_default();
            around.entry(gift.to).or_default();
            continue;
        }
        around.entry(gift.from).or_default().push(*gift);
        around.entry(gift.to).or_default().push(*gift);
    }
    for gifts in pairs.values_mut() {
        gifts.sort_by_key(|(_, gift)| gift.at);
    }
    for gifts in around.values_mut() {
        gifts.sort_by_key(|gift| gift.at);
    }
    let pair_of = |from: i32, to: i32| {
        let (giver, taker) = (&players[from as usize], &players[to as usize]);
        Pair {
            daily_production_value: giver.production,
            sender_points: giver.points,
            receiver_points: taker.points,
            know_each_other: made.group_of[from as usize].1,
        }
    };
    let empty = Vec::new();
    for ((from, to), given) in &pairs {
        let returned: Vec<Gift> = pairs
            .get(&(*to, *from))
            .unwrap_or(&empty)
            .iter()
            .map(|(_, gift)| *gift)
            .collect();
        for (key, side) in [
            (RuleKey::ArrangedBattles, Side::Giver),
            (RuleKey::ArrangedBattles, Side::Taker),
            (RuleKey::JointAttacks, Side::Giver),
            (RuleKey::Detours, Side::Giver),
        ] {
            let (accused, other) = match side {
                Side::Giver => (*from, *to),
                Side::Taker => (*to, *from),
            };
            let rule = Rule::default_for(key);
            // Somebody looks once a day.
            let (mut after, mut covered) = (0, None);
            for day in 1..=DAYS + 1 {
                let until = day * DAY * MICROS;
                let seen = &given[..given.partition_point(|(_, gift)| gift.at <= until)];
                let back = &returned[..returned.partition_point(|gift| gift.at <= until)];
                for (at, finding) in
                    look_at_pair(&rule, side, seen, back, pair_of(*from, *to), after, covered)
                {
                    covered = Some(at);
                    add(accused, Some(other), &rule, at, finding);
                }
                after = until;
            }
        }
    }
    let rule = Rule::default_for(RuleKey::Detours);
    let window = i64::from(rule.window_hours) * 3_600 * MICROS;
    for (one, gifts) in &around {
        let mut chains: BTreeMap<(i32, i32), Vec<Gift>> = BTreeMap::new();
        for gift in passed_through(*one, gifts) {
            chains.entry((gift.from, gift.to)).or_default().push(gift);
        }
        for ((from, to), passed) in &chains {
            let given: Vec<Gift> = around[from]
                .iter()
                .filter(|gift| gift.from == *from)
                .copied()
                .collect();
            for (at, finding) in
                look_at_chain(&rule, *one, passed, &given, pair_of(*from, *to), 0, None)
            {
                add(*from, Some(*to), &rule, at, finding);
            }
        }
        let me = &players[*one as usize];
        let mut covered = 0;
        for day in 1..=DAYS + 1 {
            let until = day * DAY * MICROS;
            let since = (until - window).max(covered);
            let givers: Vec<i32> = gifts
                .iter()
                .filter(|gift| gift.to == *one)
                .map(|gift| gift.from)
                .collect();
            let look = fed(*one, &givers, since, until, |player| {
                around[&player].clone()
            });
            let feeding: Vec<Feeder> = look
                .givers
                .iter()
                .map(|giver| Feeder {
                    player: giver.player,
                    value: giver.value,
                    given_in_all: giver.given_in_all,
                    days: giver.days,
                    daily_production_value: players[giver.player as usize].production,
                    points: players[giver.player as usize].points,
                })
                .collect();
            if let Some(finding) =
                feeders(&rule, me.points, me.production, look.kept_percent, &feeding)
            {
                covered = until;
                add(*one, None, &rule, until, finding);
            }
        }
    }
    all
}

/// By group, because one of several who did it is enough for staff.
fn table(made: &Made) -> BTreeMap<Group, [usize; 4]> {
    let mut found = passed_on(made);
    for (all, old) in found.iter_mut().zip(findings(&made.world)) {
        all.extend(old);
    }
    // Groups with a note, with a case, groups in all, players with a case.
    let mut rows: BTreeMap<Group, BTreeMap<usize, (bool, usize, usize)>> = BTreeMap::new();
    for ((player, group), found) in made
        .world
        .players
        .iter()
        .zip(&made.group_of)
        .zip(&mut found)
    {
        assert!(found
            .iter()
            .all(|one| one.rule == RuleKey::Automation
                || !Rule::default_for(one.rule).strong_evidence));
        let has_case = !cases(found).is_empty();
        let row = rows
            .entry(player.habit)
            .or_default()
            .entry(group.0)
            .or_default();
        row.0 |= !found.is_empty();
        row.1 += usize::from(has_case);
        row.2 += 1;
    }
    println!("group              groups    note    case   players  with case");
    let mut sums = BTreeMap::new();
    for (group, all) in rows {
        let noted = all.values().filter(|row| row.0).count();
        let cased = all.values().filter(|row| row.1 > 0).count();
        let players: usize = all.values().map(|row| row.2).sum();
        let with_case: usize = all.values().map(|row| row.1).sum();
        println!(
            "{:<18} {:>6} {:>6.1}% {:>6.1}% {:>9} {:>6} {:>5.2}%",
            format!("{group:?}"),
            all.len(),
            100.0 * noted as f64 / all.len() as f64,
            100.0 * cased as f64 / all.len() as f64,
            players,
            with_case,
            100.0 * with_case as f64 / players as f64,
        );
        sums.insert(group, [all.len(), cased, players, with_case]);
    }
    sums
}

/// Whatever a group is, hardly any of its honest players may have a case.
fn no_habit_is_a_case(sums: &BTreeMap<Group, [usize; 4]>) {
    for (group, row) in sums.iter().filter(|(group, _)| !group.cheats()) {
        assert!(row[3] * 200 < row[2], "{group:?}: {row:?}");
    }
}

fn honest(sums: &BTreeMap<Group, [usize; 4]>) -> (usize, usize) {
    let honest = sums.iter().filter(|(group, _)| !group.cheats());
    honest.fold((0, 0), |sum, (_, row)| (sum.0 + row[3], sum.1 + row[2]))
}

#[test]
fn friends_and_losers_are_left_alone_and_most_detours_are_found() {
    let sums = table(&population(
        setting("ANTIABUSE_SIM_SEED", 0x0ac2_1111_2222_3333),
        &Group::TUNED,
        setting("ANTIABUSE_SIM_EACH", 200) as usize,
    ));
    no_habit_is_a_case(&sums);
    let (with_case, players) = honest(&sums);
    println!("honest: {with_case} of {players} have a case");
    assert!(with_case * 200 < players, "clearly under one in a hundred");
    for (group, row) in &sums {
        if group.cheats() {
            // Three in ten show no connection. A stranger who robs or collects has no
            // case, or honest victims and passers-by had one too.
            let least = match group {
                Group::LetsItHappen | Group::DebrisForThird => 60,
                _ => 80,
            };
            assert!(row[1] * 100 >= row[0] * least, "{group:?}: {row:?}");
        }
    }
}

#[test]
fn groups_that_were_added_later() {
    let sums = table(&population(
        setting("ANTIABUSE_SIM_SEED", 0x0ac2_4444_5555_6666),
        &Group::LATER,
        setting("ANTIABUSE_SIM_EACH", 300) as usize,
    ));
    no_habit_is_a_case(&sums);
    let (with_case, players) = honest(&sums);
    println!("honest: {with_case} of {players} have a case");
    assert!(with_case * 100 < players);
}

/// Whatever comes out here is reported as it is.
#[test]
fn groups_that_no_limit_was_chosen_by() {
    let sums = table(&population(
        setting("ANTIABUSE_SIM_SEED", 0x0ac2_7777_8888_9999),
        &Group::FRESH,
        setting("ANTIABUSE_SIM_EACH", 300) as usize,
    ));
    no_habit_is_a_case(&sums);
    let (with_case, players) = honest(&sums);
    println!("honest: {with_case} of {players} have a case");
    assert!(with_case * 100 < players);
}

#[test]
fn whoever_is_robbed_and_whoever_robs_has_no_case() {
    let each = setting("ANTIABUSE_SIM_EACH", 300) as usize;
    let seed = setting("ANTIABUSE_SIM_SEED", 0x0ac2_aaaa_bbbb_cccc);
    no_habit_is_a_case(&table(&population(seed, &Group::LAST, each)));
}
