//! Programs that hide: random pauses, nights, breaks. No single sign tells them
//! from a person. Several signs that do not follow from each other are worth a
//! look, and never more than that (ANT-005).

use serde_json::{json, Value};

use crate::{Finding, Rule};

const DAY: i64 = 86_400;

/// How many requests of the site an account made on one day. Kept as counts
/// only: neither which pages nor when.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RequestDay {
    /// Days since 1970.
    pub day: i64,
    /// Orders to the game: launches, buildings, research, ships.
    pub orders: i64,
    /// The page for orders of one of these kinds was never loaded that day, as a
    /// set of bits.
    pub ordered: i32,
    pub opened: i32,
    /// Orders less than a quarter of a second after the last data arrived.
    pub prompt: i64,
    /// Requests that no page can send.
    pub malformed: i64,
}

/// One fleet that was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launch {
    pub at: i64,
    /// The same for the same origin, target, mission, ships and cargo.
    pub kind: i64,
    /// The game invites everybody to send the same one all day.
    pub is_expedition: bool,
}

/// Other accounts that act in step with this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InStep {
    pub accounts: i64,
    /// Of the orders of this account, how many had one of the other account
    /// beside them, in percent, for the closest of them.
    pub percent: i64,
    pub seconds_apart: i64,
}

/// What is known about how an account is played.
#[derive(Debug, Clone, Copy)]
pub struct Playing<'a> {
    /// Seconds in which something was ordered, in order.
    pub times: &'a [i64],
    pub launches: &'a [Launch],
    pub requests: &'a [RequestDay],
    pub in_step: Option<InStep>,
}

/// Where a sign comes from. Signs of one source may follow from each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Requests,
    Orders,
    Clock,
    Others,
}

struct Sign {
    name: &'static str,
    source: Source,
    /// 2 for what hardly any person does, 1 for what some do.
    weight: i64,
    words: String,
}

const fn percent(part: i64, all: i64) -> i64 {
    part * 100 / if all > 0 { all } else { 1 }
}

/// The value below which so many percent of the sorted values are.
fn quantile(sorted: &[i64], share: usize) -> i64 {
    sorted[(sorted.len() - 1) * share / 100]
}

fn from_requests(days: &[RequestDay], signs: &mut Vec<Sign>) {
    let orders: i64 = days.iter().map(|day| day.orders).sum();
    // A page that was open since yesterday is a page.
    let unopened: Vec<&RequestDay> = days
        .iter()
        .filter(|today| {
            let opened = days
                .iter()
                .filter(|day| (today.day - 1..=today.day).contains(&day.day))
                .fold(0, |all, day| all | day.opened);
            today.orders >= 5 && today.ordered & !opened != 0
        })
        .collect();
    let without: i64 = unopened.iter().map(|day| day.orders).sum();
    if unopened.len() >= 4 && without >= 40 && percent(without, orders) >= 50 {
        signs.push(Sign {
            name: "ordersWithoutPage",
            source: Source::Requests,
            weight: 2,
            words: format!(
                "On {} days it gave {without} orders without ever loading the page on which \
                 such orders are given.",
                unopened.len()
            ),
        });
    }
    let prompt: i64 = days.iter().map(|day| day.prompt).sum();
    if prompt >= 30 && percent(prompt, orders) >= 30 {
        signs.push(Sign {
            name: "ordersAtOnce",
            source: Source::Requests,
            weight: 2,
            words: format!(
                "{prompt} of {orders} orders came within a quarter of a second after the game had \
                 sent the data. Nobody reads and clicks that fast."
            ),
        });
    }
    let malformed: i64 = days.iter().map(|day| day.malformed).sum();
    let on_days = days.iter().filter(|day| day.malformed > 0).count();
    if malformed >= 10 && on_days >= 3 {
        signs.push(Sign {
            name: "impossibleRequests",
            source: Source::Requests,
            weight: 2,
            words: format!(
                "On {on_days} days the game refused {malformed} orders in a form that no page of \
                 the site can send."
            ),
        });
    }
}

fn from_launches(launches: &[Launch], signs: &mut Vec<Sign>) {
    let launches: Vec<&Launch> = launches.iter().filter(|one| !one.is_expedition).collect();
    let mut days: Vec<i64> = launches.iter().map(|launch| launch.at / DAY).collect();
    days.dedup();
    let mut kinds: Vec<i64> = launches.iter().map(|launch| launch.kind).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let all = launches.len() as i64;
    let repeated = percent(all - kinds.len() as i64, all);
    if all >= 100 && days.len() >= 9 && repeated >= 95 {
        signs.push(Sign {
            name: "sameOrders",
            source: Source::Orders,
            weight: 1,
            words: format!(
                "{all} fleets, without expeditions, on {} days were only {} different ones, with the same ships and the \
                 same cargo to the same places.",
                days.len(),
                kinds.len()
            ),
        });
    }
}

fn from_clock(times: &[i64], signs: &mut Vec<Sign>) {
    // What follows within two minutes is somebody clicking through a list, and
    // three hours are a break.
    let mut pauses: Vec<i64> = times
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|pause| (120..3 * 3_600).contains(pause))
        .collect();
    pauses.sort_unstable();
    if pauses.len() >= 200 {
        // People have a few usual pauses and a long tail of others. A random
        // number between two limits has no tail at all: even one between a and 4a has
        // its middle at 2.5a and ends below 1.6 times that.
        let (middle, high) = (quantile(&pauses, 50), quantile(&pauses, 98));
        let (low, most) = (quantile(&pauses, 2), quantile(&pauses, 90));
        if high * 10 <= middle * 16 && most <= low * 8 {
            signs.push(Sign {
                name: "pausesWithLimits",
                source: Source::Clock,
                weight: 1,
                words: format!(
                    "Of {} pauses between orders hardly one was longer than {} minutes, while {} \
                     were usual. People are now and then held up for longer.",
                    pauses.len(),
                    (high + 59) / 60,
                    middle / 60
                ),
            });
        }
    }
    let (Some(first), Some(last)) = (times.first(), times.last()) else {
        return;
    };
    // Whole days only.
    let days: Vec<i64> = (first / DAY + 1..last / DAY).collect();
    let counts: Vec<i64> = days
        .iter()
        .map(|day| {
            let start = times.partition_point(|at| *at < day * DAY);
            let end = times.partition_point(|at| *at < (day + 1) * DAY);
            (end - start) as i64
        })
        .collect();
    if counts.len() < 9 {
        return;
    }
    let mean = counts.iter().sum::<i64>() as f64 / counts.len() as f64;
    let spread = (counts
        .iter()
        .map(|count| (*count as f64 - mean).powi(2))
        .sum::<f64>()
        / counts.len() as f64)
        .sqrt();
    if mean >= 30.0 && spread <= mean * 0.12 {
        signs.push(Sign {
            name: "everyDayTheSame",
            source: Source::Clock,
            weight: 1,
            words: format!(
                "It gave about {} orders on each of {} days, never many more or fewer, whether \
                 weekend or not.",
                mean.round(),
                counts.len()
            ),
        });
    }
}

fn from_others(in_step: Option<InStep>, signs: &mut Vec<Sign>) {
    let Some(step) = in_step.filter(|step| step.accounts > 0 && step.percent >= 50) else {
        return;
    };
    let when = if step.seconds_apart <= 5 {
        "in the same moment".to_string()
    } else {
        format!("always about {} seconds apart", step.seconds_apart)
    };
    let who = match step.accounts {
        1 => "Another account acts".to_string(),
        several => format!("{several} other accounts act"),
    };
    signs.push(Sign {
        name: "inStepWithOthers",
        source: Source::Others,
        weight: 2,
        words: format!(
            "{who} in step with it: {}% of its orders have one of the other \
             account beside them, {when}.",
            step.percent
        ),
    });
}

/// The best agreement of two rhythms: how many of `mine`, in percent, have an
/// action of `theirs` beside them, always as far apart, and how far that is.
pub fn agreement(mine: &[i64], theirs: &[i64]) -> (i64, i64) {
    /// Farther apart than this is not in step.
    const FARTHEST: i64 = 900;
    const WIDTH: i64 = 5;
    let mut apart = vec![0_i64; (2 * FARTHEST / WIDTH + 1) as usize];
    for at in mine {
        let start = theirs.partition_point(|other| *other < at - FARTHEST);
        let mut before = None;
        for other in theirs[start..]
            .iter()
            .take_while(|other| **other <= at + FARTHEST)
        {
            let place = ((other - at + FARTHEST) / WIDTH) as usize;
            // Several in one moment count once.
            if before != Some(place) {
                apart[place] += 1;
                before = Some(place);
            }
        }
    }
    let (place, most) = apart
        .windows(2)
        .map(|pair| pair[0] + pair[1])
        .enumerate()
        .max_by_key(|(place, count)| (*count, -(*place as i64 - FARTHEST / WIDTH).abs()))
        .unwrap_or_default();
    let seconds = ((place as i64 + 1) * WIDTH - FARTHEST).abs();
    (percent(most, mine.len() as i64).min(100), seconds)
}

/// What the agreements with other accounts say together. Too few actions agree
/// with anything by accident.
pub fn in_step(actions: usize, agreements: &[(i64, i64)]) -> Option<InStep> {
    if actions < 60 {
        return None;
    }
    let close: Vec<&(i64, i64)> = agreements.iter().filter(|one| one.0 >= 50).collect();
    let (percent, seconds_apart) = **close.iter().max_by_key(|one| one.0)?;
    Some(InStep {
        accounts: close.len() as i64,
        percent,
        seconds_apart,
    })
}

/// Whether several independent signs say that a program hides behind an account.
pub fn hidden_automation(rule: &Rule, playing: &Playing<'_>) -> Option<Finding> {
    if (playing.times.len() as i64) < rule.param("min_actions") {
        return None;
    }
    let mut signs = Vec::new();
    from_requests(playing.requests, &mut signs);
    from_launches(playing.launches, &mut signs);
    from_clock(playing.times, &mut signs);
    from_others(playing.in_step, &mut signs);
    let weight: i64 = signs.iter().map(|sign| sign.weight).sum();
    let mut sources: Vec<Source> = signs.iter().map(|sign| sign.source).collect();
    sources.sort_unstable();
    sources.dedup();
    let is_case = weight >= rule.param("min_weight") && sources.len() >= 2;
    if !is_case && weight < 2 {
        return None;
    }
    let level = if is_case { "case" } else { "note" };
    let end = if is_case {
        "These signs do not follow from each other, so a person has to look. An unusual but \
         honest way to play is still possible, and nothing here bans by itself."
    } else {
        "That alone is no evidence of a program."
    };
    let words: Vec<&str> = signs.iter().map(|sign| sign.words.as_str()).collect();
    let names: Vec<&str> = signs.iter().map(|sign| sign.name).collect();
    let mut evidence = json!({
        "level": level,
        "explanation": format!("{} {end}", words.join(" ")),
        "signs": names,
        "independentSources": sources.len(),
        "weight": weight,
        "actions": playing.times.len(),
    });
    if let Some(step) = playing.in_step {
        evidence["accountsInStep"] = Value::from(step.accounts);
    }
    Some(Finding {
        severity: if is_case { rule.severity } else { 1 },
        evidence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{may_ban_unseen, RuleKey};

    fn rule() -> Rule {
        Rule::default_for(RuleKey::HiddenAutomation)
    }

    /// Ten to twenty minutes between orders, from eight to midnight.
    fn uniform() -> Vec<i64> {
        let mut at = 0;
        let mut out = Vec::new();
        for step in 0_i64.. {
            if at > 14 * DAY {
                break;
            }
            if at % DAY > 8 * 3_600 {
                out.push(at);
            }
            at += 600 + step * step * 7_919 % 600;
        }
        out
    }

    fn look(playing: Playing<'_>) -> Option<(String, i32, Value)> {
        hidden_automation(&rule(), &playing).map(|found| {
            assert!(!may_ban_unseen(RuleKey::HiddenAutomation, &found.evidence));
            let level = found.evidence["level"].as_str().unwrap().to_string();
            (level, found.severity, found.evidence)
        })
    }

    #[test]
    fn several_independent_signs_are_a_case_and_the_words_name_them() {
        let times = uniform();
        let launches: Vec<Launch> = times
            .iter()
            .map(|at| Launch {
                at: *at,
                kind: at % 3,
                is_expedition: false,
            })
            .collect();
        let playing = Playing {
            times: &times,
            launches: &launches,
            requests: &[],
            in_step: None,
        };
        let (level, severity, evidence) = look(playing).unwrap();
        assert_eq!((level.as_str(), severity), ("case", 3));
        assert_eq!(evidence["independentSources"], 2);
        let words = evidence["explanation"].as_str().unwrap();
        for part in [
            "only 3 different ones",
            "held up for longer",
            "a person has to look",
        ] {
            assert!(words.contains(part), "{part}: {words}");
        }
        // Whoever only sends expeditions does what the game invites to.
        let expeditions: Vec<Launch> = launches
            .iter()
            .map(|one| Launch {
                is_expedition: true,
                ..*one
            })
            .collect();
        let (level, severity, _) = look(Playing {
            launches: &expeditions,
            ..playing
        })
        .unwrap();
        assert_eq!((level.as_str(), severity), ("note", 1));
        // Signs of one source alone are none of two.
        let (level, severity, _) = look(Playing {
            launches: &[],
            ..playing
        })
        .unwrap();
        assert_eq!((level.as_str(), severity), ("note", 1));
    }

    #[test]
    fn requests_that_no_page_makes_are_a_sign_and_a_page_from_yesterday_is_none() {
        let times: Vec<i64> = (0..200).map(|step| step * step * 11).collect();
        let day = RequestDay {
            orders: 20,
            ordered: 1,
            malformed: 4,
            ..RequestDay::default()
        };
        let days: Vec<RequestDay> = (0..5)
            .map(|index| RequestDay { day: index, ..day })
            .collect();
        let look = |requests: &[RequestDay]| {
            look(Playing {
                times: &times,
                launches: &[],
                requests,
                in_step: None,
            })
        };
        let (level, _, evidence) = look(&days).unwrap();
        assert_eq!(level, "note", "one source, however much it says");
        assert_eq!(
            evidence["signs"],
            json!(["ordersWithoutPage", "impossibleRequests"])
        );
        let page: Vec<RequestDay> = days
            .iter()
            .map(|day| RequestDay {
                opened: i32::from(day.day % 2 == 0),
                malformed: 0,
                ..*day
            })
            .collect();
        assert_eq!(look(&page), None);
    }

    #[test]
    fn rhythms_agree_only_if_they_are_the_same() {
        let one: Vec<i64> = (0..300)
            .map(|step| step * 1_000 + step * step * 37 % 700)
            .collect();
        let shifted: Vec<i64> = one.iter().map(|at| at + 180).collect();
        assert_eq!(agreement(&one, &one).0, 100);
        assert!(agreement(&one, &one).1 <= 5);
        let (percent, apart) = agreement(&one, &shifted);
        assert!(
            percent == 100 && (175..=185).contains(&apart),
            "{percent} {apart}"
        );
        let other: Vec<i64> = (0..300)
            .map(|step| step * 1_000 + step * step * 53 % 900)
            .collect();
        assert!(agreement(&one, &other).0 < 30);
        assert_eq!(agreement(&[], &one).0, 0);
        assert_eq!(agreement(&one, &[]).0, 0);
    }
}
