//! Whether a program plays instead of a person (ANT-002, ANT-005).
//!
//! The page shows when a fleet is back, so equal pauses are what an attentive
//! player produces. They are no evidence by themselves. Only what nobody can do,
//! not even several people who take turns, counts towards a ban without a person
//! who looked at it.

use serde_json::{json, Value};

use crate::{Finding, Rule, RuleKey};

const DAY: i64 = 86_400;
const HOUR: i64 = 3_600;

// The limits of what is beyond a person. Staff can switch such bans off, but no
// setting makes them easier: every one of these has to be crossed at once.

/// Nobody goes without more than 90 minutes of sleep for four days.
const SLEEPLESS_DAYS: i64 = 4;
const SLEEPLESS_PAUSE: i64 = 90 * 60;
/// One second early or late. The clock of the database is read in whole seconds.
const BEAT_WIDTH: i64 = 2;
/// Above what counts as striking: even two people with perfect timing are distracted
/// more often than once in a hundred times.
const BEAT_PERCENT: i64 = 99;
/// So often in one go. At one flight an hour, two sharp people can get through four
/// days with hardly a slip; three hundred times they cannot.
const BEATS: i64 = 300;
/// So long every single pause was on the beat. People who take turns miss some.
const UNBROKEN: i64 = 24 * HOUR;

/// From here on a rhythm is worth a look by a person.
const STRIKING_PERCENT: i64 = 97;
const STRIKING_BEATS: i64 = 60;
/// Less time than this says nothing at all.
const MIN_SPAN: i64 = 2 * DAY;

/// How much a finding says, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    /// Unusual. It opens no case, however often it is found.
    Note,
    /// For a person to look at. It counts towards no ban by itself.
    Case,
    BeyondAPerson,
}

impl Level {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Case => "case",
            Self::BeyondAPerson => BEYOND_A_PERSON,
        }
    }
}

const BEYOND_A_PERSON: &str = "beyond_a_person";

/// Whether a finding may count towards a ban although nobody looked at it, if
/// staff let its rule. Findings about a rhythm from before levels were written
/// down may not: they were made of quick reactions to a countdown.
pub fn may_ban_unseen(key: RuleKey, evidence: &Value) -> bool {
    key.can_be_strong() && evidence["level"] == BEYOND_A_PERSON
}

/// Until when earlier findings of each level have dealt with the play of the
/// account, in seconds. Zero if there is none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dealt {
    pub note: i64,
    pub case: i64,
    /// Also until the last ban.
    pub beyond_a_person: i64,
}

/// Actions while an agent of the player was at work, which the policy for MCP
/// allowed, say nothing about the player. `calls` are first and last seconds.
pub fn without_agents(times: &[i64], calls: &[(i64, i64)]) -> Vec<i64> {
    let mut calls = calls.to_vec();
    calls.sort_unstable();
    let mut left = Vec::with_capacity(times.len());
    let (mut next, mut busy_until) = (0, i64::MIN);
    for at in times {
        while calls.get(next).is_some_and(|call| call.0 <= *at) {
            busy_until = busy_until.max(calls[next].1);
            next += 1;
        }
        if *at > busy_until {
            left.push(*at);
        }
    }
    left
}

struct Rhythm {
    actions: usize,
    span: i64,
    longest_pause: i64,
    /// Between the first actions of two visits. What follows within the shortest
    /// pause of the rule is somebody clicking through a list.
    pauses: usize,
    /// Pauses that are equal within the tolerance of the rule, in percent.
    regular_percent: i64,
    /// The same to the second.
    beat: i64,
    on_beat: i64,
    /// The longest time without a single pause off the beat, in seconds.
    unbroken: i64,
}

/// The most sorted values within a window, and where it starts.
fn densest(sorted: &[i64], width: i64) -> (i64, i64) {
    let (mut start, mut most, mut low) = (0, 0, 0);
    for end in 0..sorted.len() {
        while sorted[end] - sorted[start] > width {
            start += 1;
        }
        if end + 1 - start > most {
            most = end + 1 - start;
            low = sorted[start];
        }
    }
    (most as i64, low)
}

fn percent(part: i64, all: usize) -> i64 {
    part * 100 / all.max(1) as i64
}

impl Rhythm {
    fn of(rule: &Rule, times: &[i64]) -> Option<Self> {
        let (first, last) = (*times.first()?, *times.last()?);
        let span = last - first;
        if (times.len() as i64) < rule.param("min_actions") || span < MIN_SPAN {
            return None;
        }
        let mut visits = vec![first];
        let mut longest_pause = 0;
        for pair in times.windows(2) {
            let pause = pair[1] - pair[0];
            longest_pause = longest_pause.max(pause);
            if pause >= rule.param("min_interval_seconds") {
                visits.push(pair[1]);
            }
        }
        let pauses: Vec<i64> = visits.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let mut sorted = pauses.clone();
        sorted.sort_unstable();
        let (regular, _) = densest(&sorted, 2 * rule.param("tolerance_seconds"));
        let (on_beat, beat) = densest(&sorted, BEAT_WIDTH);
        let (mut unbroken, mut stretch) = (0, 0);
        for pause in &pauses {
            stretch = if (beat..=beat + BEAT_WIDTH).contains(pause) {
                stretch + pause
            } else {
                0
            };
            unbroken = unbroken.max(stretch);
        }
        Some(Self {
            actions: times.len(),
            span,
            longest_pause,
            pauses: pauses.len(),
            regular_percent: percent(regular, pauses.len()),
            beat: beat + BEAT_WIDTH / 2,
            on_beat,
            unbroken,
        })
    }

    fn beat_percent(&self) -> i64 {
        percent(self.on_beat, self.pauses)
    }

    /// No pause that is long enough to sleep.
    fn sleepless(&self, rule: &Rule) -> bool {
        self.span >= rule.param("rest_days").max(SLEEPLESS_DAYS) * DAY
            && self.longest_pause <= SLEEPLESS_PAUSE
    }

    fn level(&self, rule: &Rule) -> Option<Level> {
        let sleepless = self.sleepless(rule);
        if sleepless
            && self.beat_percent() >= BEAT_PERCENT
            && self.on_beat >= BEATS
            && self.unbroken >= UNBROKEN
        {
            return Some(Level::BeyondAPerson);
        }
        let striking = self.beat_percent() >= STRIKING_PERCENT && self.on_beat >= STRIKING_BEATS;
        if sleepless || striking {
            return Some(Level::Case);
        }
        let regular = self.pauses as i64 * 2 >= rule.param("min_actions")
            && self.regular_percent >= rule.param("regular_percent");
        (regular || self.little_rest(rule)).then_some(Level::Note)
    }

    fn little_rest(&self, rule: &Rule) -> bool {
        self.span >= rule.param("rest_days") * DAY
            && self.longest_pause < rule.param("rest_minutes") * 60
    }

    /// What staff read: the evidence, and why a person can or cannot have done it.
    fn explain(&self, rule: &Rule, level: Level) -> String {
        let days = format!("{:.1} days", self.span as f64 / DAY as f64);
        let pause = length(self.longest_pause);
        let rhythm = format!(
            "{} of {} pauses between two visits lasted {} seconds, at most one second more or less",
            self.on_beat, self.pauses, self.beat
        );
        let awake = format!(
            "The account acted {} times in {days} and never paused for longer than {pause}, day or night.",
            self.actions
        );
        match level {
            Level::BeyondAPerson => format!(
                "{awake} {rhythm}, for {} on end without a single exception. \
                 A person could not have done this: nobody stays awake for {days} with no more \
                 than {pause} of sleep at a time, and people who take turns do not hit the same \
                 second every time for a day and a night.",
                length(self.unbroken)
            ),
            Level::Case if self.sleepless(rule) => format!(
                "{awake} One person cannot stay awake that long, but two people who share the \
                 account can do this, and {rhythm}, which is not regular enough to prove a \
                 program. So a person has to look, and nothing here bans by itself."
            ),
            Level::Case => format!(
                "{rhythm}. That is what a program does. Somebody who waits for a countdown with \
                 great care may come close, and the longest pause was {pause}, so the account may \
                 have slept. So a person has to look, and nothing here bans by itself."
            ),
            Level::Note if self.little_rest(rule) => format!(
                "{awake} That is little sleep, but an alarm clock, a small child, shift work or a \
                 second person can explain it. It is no evidence of a program."
            ),
            Level::Note => format!(
                "{rhythm}. Whoever sends a fleet again when its countdown ends plays like this. \
                 It is no evidence of a program."
            ),
        }
    }
}

fn length(seconds: i64) -> String {
    if seconds >= 2 * HOUR {
        format!("{:.1} hours", seconds as f64 / HOUR as f64)
    } else {
        format!("{} minutes", seconds / 60)
    }
}

/// `times` are the moments at which a player did something, in seconds and in
/// order. Each level looks at the time since it was last found, so a note does
/// not keep a program from being recognized later, and nothing counts twice.
pub fn automation(rule: &Rule, times: &[i64], dealt: Dealt) -> Option<Finding> {
    let case = dealt.case.max(dealt.beyond_a_person);
    for (since, least) in [
        (dealt.beyond_a_person, Level::BeyondAPerson),
        (case, Level::Case),
        (case.max(dealt.note), Level::Note),
    ] {
        let new = &times[times.partition_point(|at| *at <= since)..];
        let Some(rhythm) = Rhythm::of(rule, new) else {
            continue;
        };
        let Some(level) = rhythm.level(rule).filter(|level| *level >= least) else {
            continue;
        };
        let severity = match level {
            Level::Note => 1,
            Level::Case => rule.severity,
            Level::BeyondAPerson => (rule.severity + 1).min(5),
        };
        return Some(Finding {
            severity,
            evidence: json!({
                "level": level.as_str(),
                "explanation": rhythm.explain(rule, level),
                "actions": rhythm.actions,
                "days": rhythm.span / DAY,
                "longestPauseMinutes": rhythm.longest_pause / 60,
                "pauses": rhythm.pauses,
                "usualPauseSeconds": rhythm.beat,
                "equalToTheSecond": rhythm.on_beat,
                "equalToTheSecondPercent": rhythm.beat_percent(),
                "unbrokenHours": rhythm.unbroken / HOUR,
                "regularPercent": rhythm.regular_percent,
                "noSleep": rhythm.sleepless(rule),
            }),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuleAction;

    fn rule() -> Rule {
        Rule::default_for(RuleKey::Automation)
    }

    fn clock(days: i64, step: i64) -> Vec<i64> {
        (0..days * DAY / step)
            .map(|index| index * step + index % 2)
            .collect()
    }

    fn level(times: &[i64]) -> Option<String> {
        automation(&rule(), times, Dealt::default())
            .map(|found| found.evidence["level"].as_str().unwrap().to_string())
    }

    #[test]
    fn a_clock_day_and_night_is_beyond_a_person_and_the_words_say_why() {
        let found = automation(&rule(), &clock(5, 600), Dealt::default()).unwrap();
        assert_eq!(found.severity, 4);
        assert!(may_ban_unseen(RuleKey::Automation, &found.evidence));
        let words = found.evidence["explanation"].as_str().unwrap();
        for part in [
            "718 of 718 pauses",
            "600 seconds",
            "5.0 days",
            "10 minutes",
            "A person could not have done this",
        ] {
            assert!(words.contains(part), "{part}: {words}");
        }
    }

    /// Every sign is needed. Without any one of them it is for a person.
    #[test]
    fn one_missing_sign_is_enough_to_leave_it_to_a_person() {
        // Nobody acts for seven hours a night.
        let night: Vec<i64> = clock(5, 600)
            .into_iter()
            .filter(|at| at % DAY >= 7 * HOUR)
            .collect();
        assert_eq!(level(&night).as_deref(), Some("case"));
        // Around the clock, but every twentieth time three seconds late.
        let missed: Vec<i64> = clock(5, 600)
            .into_iter()
            .enumerate()
            .map(|(index, at)| at + 3 * i64::from(index % 20 == 0))
            .collect();
        assert_eq!(level(&missed).as_deref(), Some("case"));
        assert_eq!(level(&clock(3, 600)).as_deref(), Some("case"));
        assert_eq!(level(&clock(1, 600)), None, "a day says nothing");
        for times in [night, missed] {
            let found = automation(&rule(), &times, Dealt::default()).unwrap();
            assert_eq!(found.severity, 3);
            assert!(!may_ban_unseen(RuleKey::Automation, &found.evidence));
        }
    }

    #[test]
    fn a_player_with_uneven_pauses_and_a_night_is_not_noticed() {
        let person: Vec<i64> = (0..5)
            .flat_map(|day| (0..40).map(move |step| day * DAY + step * step * 30))
            .collect();
        assert_eq!(level(&person), None);
    }

    /// Whatever staff set, the limits of what is beyond a person stay.
    #[test]
    fn no_setting_makes_a_ban_without_a_person_easier() {
        let mut loose = rule();
        loose.severity = 5;
        loose.action = RuleAction::PermanentBan;
        for spec in RuleKey::Automation.params() {
            let easiest = match spec.name {
                "tolerance_seconds" | "rest_minutes" => spec.max,
                _ => spec.min,
            };
            loose.params.insert(spec.name.to_string(), easiest);
        }
        assert_eq!(loose.check(), Ok(()));
        let evening: Vec<i64> = clock(5, 600)
            .into_iter()
            .filter(|at| at % DAY >= 17 * HOUR)
            .collect();
        let uneven: Vec<i64> = (0..5 * 144)
            .map(|step| step * 600 + step * step % 7)
            .collect();
        for times in [evening, uneven] {
            let found = automation(&loose, &times, Dealt::default()).unwrap();
            assert!(!may_ban_unseen(RuleKey::Automation, &found.evidence));
        }
    }

    #[test]
    fn a_note_does_not_hide_a_program_and_nothing_counts_twice() {
        let times = clock(5, 600);
        let dealt = Dealt {
            note: 4 * DAY,
            case: 3 * DAY,
            beyond_a_person: 0,
        };
        let found = automation(&rule(), &times, dealt).unwrap();
        assert_eq!(found.evidence["level"], BEYOND_A_PERSON);
        let dealt = Dealt {
            beyond_a_person: 5 * DAY,
            ..dealt
        };
        assert_eq!(automation(&rule(), &times, dealt), None);
        assert_eq!(automation(&rule(), &[], Dealt::default()), None);
    }

    #[test]
    fn what_an_agent_did_is_not_the_player() {
        let calls = [(90, 110), (100, 101), (300, 300)];
        assert_eq!(
            without_agents(&[80, 90, 105, 110, 111, 300, 301], &calls),
            [80, 111, 301]
        );
        assert_eq!(without_agents(&[1, 2], &[]), [1, 2]);
    }

    #[test]
    fn findings_from_before_this_rule_ban_nobody() {
        let old = json!({"regular": true, "noRest": true});
        assert!(!may_ban_unseen(RuleKey::Automation, &old));
        // Nor does anything that one player gave another.
        let proof = json!({"level": BEYOND_A_PERSON});
        for key in RuleKey::ALL {
            assert_eq!(may_ban_unseen(*key, &proof), *key == RuleKey::Automation);
        }
    }
}
