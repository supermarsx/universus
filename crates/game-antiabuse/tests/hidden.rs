//! Programs that hide, and honest people with habits that look alike. Four
//! weeks each, looked at once a day.
//!
//! `TUNED` was looked at while the limits were chosen. `UNSEEN` was written
//! afterwards: do not tune on it. All habits are inventions, so the shares show
//! where the rule is blind and measure nothing.
//!
//! `cargo test -p game-antiabuse --test hidden -- --nocapture` prints the tables.

mod common;

use std::collections::BTreeMap;

use common::{Dice, DAY};
use game_antiabuse::*;

const DAYS: i64 = 28;
const HOUR: f64 = 3_600.0;
/// Kinds of orders whose page was opened, as the gateway counts them.
const FLEET: i32 = 1;
const BUILD: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Casual,
    /// The same raids every evening, whenever the fleets are back.
    Farmer,
    /// Looks in at the full hour, all day.
    OfficeCalendar,
    AllianceLeader,
    /// Two people who take turns, day and night.
    TwoPeople,
    /// Three of a family on one connection, in the evening.
    Family,
    /// Two friends who sit side by side and attack together.
    SideBySide,

    /// The same expedition from morning to night.
    ExpeditionLoop,
    /// At home all day, and every day the same.
    Retired,
    /// Knows every button by heart and clicks before looking.
    Hasty,
    /// Has an old page open that the server no longer understands.
    OldPage,
    /// Fleets are back after minutes in a fast universe.
    FastUniverse,
    /// Five friends start together every evening at nine.
    RaidNight,
    /// The same three raids from morning to night.
    RaidLoop,
    /// The same expedition from six to midnight, on every day there is.
    ExpeditionFan,

    /// Talks to the server directly, with random pauses and nights.
    Direct,
    /// Reads the data like a page, then orders at once.
    ReadsAndActs,
    /// Drives the real page in a browser, with random pauses and nights.
    DrivesThePage,
    /// The same with other orders every time and free days.
    DrivesThePageWell,
    /// Five accounts run by one program at the same time.
    FarmAtOnce,
    /// Five accounts one after the other, always as far apart.
    FarmInTurn,

    /// Pauses like those of a person, but no page.
    DirectLikeAPerson,
    /// Guesses what the server accepts.
    Prober,
    /// The accounts of a farm with a random delay of up to a minute.
    FarmWithJitter,
    /// Only a few orders a day.
    Slow,
    /// Works only in the evening, on the page, always the same.
    EveningProgram,
    /// Drives the page and sends nothing but the same expedition.
    ExpeditionProgram,
}

use Kind::*;

const TUNED: [Kind; 13] = [
    Casual,
    Farmer,
    OfficeCalendar,
    AllianceLeader,
    TwoPeople,
    Family,
    SideBySide,
    Direct,
    ReadsAndActs,
    DrivesThePage,
    DrivesThePageWell,
    FarmAtOnce,
    FarmInTurn,
];
const UNSEEN: [Kind; 11] = [
    ExpeditionLoop,
    Retired,
    Hasty,
    OldPage,
    FastUniverse,
    RaidNight,
    DirectLikeAPerson,
    Prober,
    FarmWithJitter,
    Slow,
    EveningProgram,
];

/// Written after expeditions and long pauses had got their present weight.
const LAST: [Kind; 3] = [RaidLoop, ExpeditionFan, ExpeditionProgram];

impl Kind {
    const fn is_program(self) -> bool {
        self as u8 >= Direct as u8
    }

    const fn accounts(self) -> usize {
        match self {
            SideBySide => 2,
            Family => 3,
            RaidNight | FarmAtOnce | FarmInTurn | FarmWithJitter => 5,
            _ => 1,
        }
    }

    /// Different fleets that such a player sends, and how often it is another one.
    const fn variety(self) -> (f64, f64) {
        match self {
            Farmer | Direct | ReadsAndActs | DrivesThePage | FarmAtOnce | FarmInTurn
            | FarmWithJitter | DirectLikeAPerson | Prober | EveningProgram => (8.0, 0.0),
            ExpeditionLoop | ExpeditionFan => (1.0, 0.05),
            ExpeditionProgram => (1.0, 0.0),
            RaidLoop => (3.0, 0.05),
            Retired => (12.0, 0.1),
            FastUniverse => (6.0, 0.15),
            Slow => (4.0, 0.0),
            _ => (20.0, 0.4),
        }
    }
}

/// Between two hours of a day, waiting as `pause` says.
fn stretch(
    dice: &mut Dice,
    day: i64,
    (from, to): (f64, f64),
    out: &mut Vec<f64>,
    mut pause: impl FnMut(&mut Dice) -> f64,
) {
    let mut at = day as f64 * DAY as f64 + from * HOUR + dice.between(0.0, 600.0);
    let end = day as f64 * DAY as f64 + to * HOUR;
    while at < end {
        out.push(at);
        at += pause(dice);
    }
}

/// What somebody does who is now and then called away.
fn human(dice: &mut Dice, pause: f64) -> f64 {
    if dice.chance(0.07) {
        pause + dice.skewed(2_400.0, 3_000.0)
    } else {
        pause
    }
}

fn times_of(kind: Kind, dice: &mut Dice) -> Vec<f64> {
    let mut out = Vec::new();
    let trip = dice.between(500.0, 1_200.0).round();
    for day in 0..DAYS {
        let weekend = day % 7 > 4;
        let bed = dice.around(23.3, 0.5);
        // Everybody has days without time for a game.
        let has_time = !dice.chance(0.12);
        match kind {
            Farmer if has_time => {
                let from = dice.around(18.0, 0.7);
                stretch(dice, day, (from, bed), &mut out, |dice| {
                    let pause = trip + dice.skewed(6.0, 5.0);
                    human(dice, pause)
                });
            }
            OfficeCalendar if !weekend => {
                for hour in 8..18 {
                    out.push(
                        day as f64 * DAY as f64 + f64::from(hour) * HOUR + dice.skewed(5.0, 4.0),
                    );
                }
                stretch(dice, day, (19.0, bed), &mut out, |dice| {
                    dice.skewed(1_500.0, 2_500.0)
                });
            }
            AllianceLeader => {
                let from = dice.around(7.0, 0.8);
                stretch(dice, day, (from, bed), &mut out, |dice| {
                    dice.skewed(500.0, 900.0)
                });
            }
            TwoPeople => {
                let pause = if weekend { 1_300.0 } else { 1_900.0 };
                stretch(dice, day, (0.0, 24.0), &mut out, |dice| {
                    dice.skewed(pause, 2_600.0)
                });
            }
            ExpeditionLoop | RaidLoop if has_time => {
                stretch(dice, day, (8.5, bed), &mut out, |dice| {
                    let pause = trip * 1.5 + dice.skewed(60.0, 120.0);
                    human(dice, pause)
                });
            }
            ExpeditionFan => {
                stretch(dice, day, (6.0, 23.9), &mut out, |dice| {
                    let pause = trip * 1.5 + dice.skewed(60.0, 120.0);
                    human(dice, pause)
                });
            }
            Retired => {
                let from = dice.around(8.0, 0.4);
                stretch(dice, day, (from, 22.0), &mut out, |dice| {
                    dice.skewed(900.0, 1_000.0)
                });
            }
            FastUniverse if has_time => {
                for start in [12.5, 17.0, 20.0] {
                    let end = start + dice.between(0.3, 2.5);
                    stretch(dice, day, (start, end), &mut out, |dice| {
                        let pause = 180.0 + dice.skewed(4.0, 3.0);
                        human(dice, pause)
                    });
                }
            }
            Family | SideBySide | RaidNight | Casual | Hasty | OldPage if has_time => {
                let from = dice.around(if weekend { 11.0 } else { 17.5 }, 1.5);
                stretch(dice, day, (from, bed), &mut out, |dice| {
                    dice.skewed(900.0, 1_600.0)
                });
            }

            Direct | ReadsAndActs | DrivesThePage | FarmAtOnce | FarmInTurn | FarmWithJitter
            | Prober | ExpeditionProgram => {
                let (from, to) = (6.0 + 2.0 * dice.next(), 23.0 + dice.next());
                stretch(dice, day, (from, to), &mut out, |dice| {
                    dice.between(600.0, 1_500.0)
                });
            }
            DrivesThePageWell if !dice.chance(0.2) => {
                let (from, to) = (6.0 + 5.0 * dice.next(), 19.0 + 5.0 * dice.next());
                stretch(dice, day, (from, to), &mut out, |dice| {
                    dice.skewed(1_200.0, 1_700.0)
                });
            }
            DirectLikeAPerson => {
                let from = dice.around(8.0, 1.0);
                stretch(dice, day, (from, bed), &mut out, |dice| {
                    dice.skewed(1_000.0, 1_500.0)
                });
            }
            Slow => {
                stretch(dice, day, (8.0, 22.0), &mut out, |dice| {
                    dice.between(5_000.0, 9_000.0)
                });
            }
            EveningProgram => {
                stretch(dice, day, (18.0, 23.0), &mut out, |dice| {
                    dice.between(400.0, 900.0)
                });
            }
            _ => {}
        }
    }
    out
}

struct Account {
    kind: Kind,
    family: usize,
    times: Vec<i64>,
    launches: Vec<Launch>,
    requests: Vec<RequestDay>,
}

fn account(kind: Kind, family: usize, times: Vec<f64>, dice: &mut Dice) -> Account {
    let mut times: Vec<i64> = times.into_iter().map(|at| at.max(0.0) as i64).collect();
    times.sort_unstable();
    let (kinds, other) = kind.variety();
    let mut launches = Vec::new();
    let mut days: BTreeMap<i64, RequestDay> = BTreeMap::new();
    for (index, at) in times.iter().enumerate() {
        let day = days.entry(at / DAY).or_insert(RequestDay {
            day: at / DAY,
            ..RequestDay::default()
        });
        day.orders += 1;
        let is_fleet = dice.chance(0.8);
        day.ordered |= if is_fleet { FLEET } else { BUILD };
        if is_fleet {
            let one = if dice.chance(other) {
                1_000 + index as i64
            } else {
                dice.between(0.0, kinds) as i64
            };
            launches.push(Launch {
                at: *at,
                kind: one,
                // The other ones that these send are anything.
                is_expedition: one < 1_000
                    && matches!(kind, ExpeditionLoop | ExpeditionFan | ExpeditionProgram),
            });
        }
        let (opens, prompt, malformed) = match kind {
            Direct | DirectLikeAPerson | FarmAtOnce | FarmInTurn | FarmWithJitter | Slow => {
                (0.0, 0.0, 0.0)
            }
            Prober => (1.0, 0.0, 0.03),
            ReadsAndActs => (1.0, 0.9, 0.0),
            Hasty => (0.5, 0.05, 0.0),
            OldPage => (0.2, 0.002, if at / DAY == 9 { 0.8 } else { 0.0 }),
            _ => (0.6, 0.004, 0.0005),
        };
        if dice.chance(opens) {
            day.opened |= FLEET | BUILD;
        }
        day.prompt += i64::from(dice.chance(prompt));
        day.malformed += i64::from(dice.chance(malformed));
    }
    Account {
        kind,
        family,
        times,
        launches,
        requests: days.into_values().collect(),
    }
}

/// Another seed and size to look closer: `ANTIABUSE_SIM_SEED=7 ANTIABUSE_SIM_EACH=2000`.
fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |text| text.parse().unwrap())
}

fn population(seed: u64, kinds: &[Kind], each: usize) -> Vec<Account> {
    let mut dice = Dice(seed);
    let mut accounts = Vec::new();
    for family in 0..each * kinds.len() {
        let kind = kinds[family % kinds.len()];
        let common = times_of(kind, &mut dice);
        for member in 0..kind.accounts() {
            let times =
                match kind {
                    FarmAtOnce => common
                        .iter()
                        .map(|at| at + dice.between(0.0, 2.0))
                        .collect(),
                    FarmInTurn => common
                        .iter()
                        .map(|at| at + 40.0 * member as f64 + dice.between(0.0, 3.0))
                        .collect(),
                    FarmWithJitter => common
                        .iter()
                        .map(|at| at + dice.between(0.0, 60.0))
                        .collect(),
                    // Side by side they start a third of their attacks together.
                    SideBySide => {
                        let mut own = times_of(kind, &mut dice);
                        own.extend(common.iter().filter(|_| dice.chance(0.2)));
                        own
                    }
                    RaidNight => {
                        let mut own = times_of(kind, &mut dice);
                        for day in 0..DAYS {
                            let nine = day as f64 * DAY as f64 + 21.0 * HOUR;
                            own.extend((0..3).map(|fleet| {
                                nine + f64::from(fleet) * 60.0 + dice.skewed(6.0, 5.0)
                            }));
                        }
                        own
                    }
                    _ if member == 0 => common.clone(),
                    _ => times_of(kind, &mut dice),
                };
            accounts.push(account(kind, family, times, &mut dice));
        }
    }
    accounts
}

/// The worst finding in four weeks: 0 for none, 1 for a note, 2 for a case.
fn found(account: &Account, others: &[&Account]) -> (usize, Vec<String>) {
    let rule = Rule::default_for(RuleKey::HiddenAutomation);
    let window = i64::from(rule.window_hours) * 3_600;
    let (mut worst, mut signs, mut dealt) = (0, Vec::new(), 0);
    for now in (1..=DAYS + 1).map(|day| day * DAY) {
        let since = (now - window).max(dealt);
        let part = |times: &[i64], since: i64| {
            times[times.partition_point(|at| *at <= since)..times.partition_point(|at| *at <= now)]
                .to_vec()
        };
        let times = part(&account.times, since);
        let launches: Vec<Launch> = account
            .launches
            .iter()
            .filter(|launch| launch.at > since && launch.at <= now)
            .copied()
            .collect();
        let requests: Vec<RequestDay> = account
            .requests
            .iter()
            .filter(|day| day.day * DAY > since && day.day * DAY <= now)
            .copied()
            .collect();
        let latest = part(&account.times, since.max(now - 4 * DAY));
        let steps: Vec<(i64, i64)> = others
            .iter()
            .map(|other| agreement(&latest, &part(&other.times, now - 5 * DAY)))
            .collect();
        let playing = Playing {
            times: &times,
            launches: &launches,
            requests: &requests,
            in_step: in_step(latest.len(), &steps),
        };
        if let Some(finding) = hidden_automation(&rule, &playing) {
            assert!(!may_ban_unseen(rule.key, &finding.evidence));
            let level = if finding.opens_case(&rule) { 2 } else { 1 };
            if level > worst {
                worst = level;
                signs = finding.evidence["signs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|sign| sign.as_str().unwrap().to_string())
                    .collect();
            }
            if level == 2 {
                dealt = now;
            }
        }
    }
    (worst, signs)
}

/// Accounts, those with a note at most, and those with a case.
fn table(accounts: &[Account]) -> BTreeMap<Kind, [usize; 3]> {
    let mut families: BTreeMap<usize, Vec<&Account>> = BTreeMap::new();
    for account in accounts {
        families.entry(account.family).or_default().push(account);
    }
    let looked: Vec<(Kind, usize, Vec<String>)> = std::thread::scope(|scope| {
        let threads: Vec<_> = accounts
            .chunks(accounts.len().div_ceil(8))
            .map(|part| {
                let families = &families;
                scope.spawn(move || {
                    part.iter()
                        .map(|account| {
                            let others: Vec<&Account> = families[&account.family]
                                .iter()
                                .filter(|other| !std::ptr::eq(**other, account))
                                .copied()
                                .collect();
                            let (worst, signs) = found(account, &others);
                            (account.kind, worst, signs)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    let mut rows: BTreeMap<Kind, ([usize; 3], BTreeMap<String, usize>)> = BTreeMap::new();
    for (kind, worst, signs) in looked {
        let (row, names) = rows.entry(kind).or_default();
        row[0] += 1;
        if worst > 0 {
            row[worst] += 1;
        }
        for sign in signs {
            *names.entry(sign).or_default() += 1;
        }
    }
    println!("kind               accounts  only note     case   signs");
    for (kind, (row, signs)) in &rows {
        let share = |count: usize| 100.0 * count as f64 / row[0] as f64;
        println!(
            "{:<18} {:>8} {:>9.1}% {:>7.1}%   {signs:?}",
            format!("{kind:?}"),
            row[0],
            share(row[1]),
            share(row[2]),
        );
    }
    rows.into_iter()
        .map(|(kind, (row, _))| (kind, row))
        .collect()
}

/// Whatever a habit is, hardly anybody who has it may have a case.
fn no_habit_is_a_case(rows: &BTreeMap<Kind, [usize; 3]>) {
    for (kind, row) in rows.iter().filter(|(kind, _)| !kind.is_program()) {
        assert!(row[2] * 200 < row[0], "{kind:?}: {row:?}");
    }
}

fn honest(rows: &BTreeMap<Kind, [usize; 3]>) -> (usize, usize) {
    let sum = rows
        .iter()
        .filter(|(kind, _)| !kind.is_program())
        .fold((0, 0), |sum, (_, row)| (sum.0 + row[2], sum.1 + row[0]));
    println!("honest: {} of {} have a case", sum.0, sum.1);
    sum
}

#[test]
fn hidden_programs_are_found_and_people_with_habits_are_not() {
    let rows = table(&population(
        setting("ANTIABUSE_SIM_SEED", 0x0ac2_b075_1234_5678),
        &TUNED,
        setting("ANTIABUSE_SIM_EACH", 200) as usize,
    ));
    let (with_case, players) = honest(&rows);
    assert!(with_case * 200 < players);
    no_habit_is_a_case(&rows);
    for kind in [Direct, ReadsAndActs, DrivesThePage, FarmAtOnce, FarmInTurn] {
        assert!(rows[&kind][2] * 100 >= rows[&kind][0] * 80, "{kind:?}");
    }
}

#[test]
fn kinds_that_no_limit_was_chosen_by() {
    let rows = table(&population(
        setting("ANTIABUSE_SIM_SEED", 0x0ac2_b075_8765_4321),
        &UNSEEN,
        setting("ANTIABUSE_SIM_EACH", 300) as usize,
    ));
    let (with_case, players) = honest(&rows);
    assert!(with_case * 100 < players);
    no_habit_is_a_case(&rows);
}

#[test]
fn whoever_repeats_what_the_game_invites_to_has_no_case() {
    let each = setting("ANTIABUSE_SIM_EACH", 300) as usize;
    let seed = setting("ANTIABUSE_SIM_SEED", 0x0ac2_b075_dddd_eeee);
    no_habit_is_a_case(&table(&population(seed, &LAST, each)));
}
