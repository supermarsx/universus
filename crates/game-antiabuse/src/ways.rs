//! Ways besides transports to pass something on: battles that one side loses on
//! purpose, joint attacks, depots, and other players in between. Friends do most
//! of this too, so every finding is for a person.

use serde_json::{json, Value};

use crate::{Finding, Rule, RuleKey};

/// How something went from one account to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Way {
    Transport,
    Trade,
    Treasury,
    Depot,
    /// An attack that could not succeed, whose debris the attacked one collected.
    HopelessAttack,
    /// Fleets or stock that somebody who was there left to an attacker.
    LeftToBeTaken,
    /// Debris that somebody collected who had no part in the battle.
    DebrisLeft,
    /// Loot of a joint attack beyond the own part in it.
    JointAttack,
}

impl Way {
    pub const ALL: [Self; 8] = [
        Self::Transport,
        Self::Trade,
        Self::Treasury,
        Self::Depot,
        Self::HopelessAttack,
        Self::LeftToBeTaken,
        Self::DebrisLeft,
        Self::JointAttack,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Transport => "transport",
            Self::Trade => "trade",
            Self::Treasury => "treasury",
            Self::Depot => "depot",
            Self::HopelessAttack => "hopeless_attack",
            Self::LeftToBeTaken => "left_to_be_taken",
            Self::DebrisLeft => "debris_left",
            Self::JointAttack => "joint_attack",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|way| way.as_str() == name)
    }

    pub const fn is_battle(self) -> bool {
        matches!(
            self,
            Self::HopelessAttack | Self::LeftToBeTaken | Self::DebrisLeft
        )
    }

    const fn words(self) -> &'static str {
        match self {
            Self::Transport => "by transports",
            Self::Trade => "by trades below the price",
            Self::Treasury => "through an alliance treasury",
            Self::Depot => "from an alliance depot",
            Self::HopelessAttack => "by attacks without a chance",
            Self::LeftToBeTaken => "by leaving it to an attacker",
            Self::DebrisLeft => "by leaving debris",
            Self::JointAttack => "by the loot of joint attacks",
        }
    }
}

/// One battle between two players, with values in units of the reference price.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Battle {
    pub attacker_had: i64,
    pub attacker_lost: i64,
    pub defender_had: i64,
    pub defender_lost: i64,
    /// Between the launch and the impact, in seconds.
    pub warning: i64,
    /// The defender gave orders meanwhile.
    pub defender_was_there: bool,
}

/// Long enough to send a fleet away.
const ENOUGH_WARNING: i64 = 600;

/// What makes a battle look lost on purpose. Most battles are just battles.
pub fn arranged(battle: &Battle) -> Option<Way> {
    let nearly_all = |lost: i64, had: i64| had > 0 && lost / 9 >= had / 10;
    let hardly = |lost: i64, other: i64| lost <= other / 20;
    if nearly_all(battle.attacker_lost, battle.attacker_had)
        && hardly(battle.defender_lost, battle.attacker_lost)
        && battle.defender_had / 3 >= battle.attacker_had
    {
        return Some(Way::HopelessAttack);
    }
    let is_walkover = hardly(battle.attacker_lost, battle.attacker_had);
    (battle.defender_was_there && battle.warning >= ENOUGH_WARNING && is_walkover)
        .then_some(Way::LeftToBeTaken)
}

/// A fleet in a joint attack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JointFleet {
    pub player: i32,
    /// Value of its ships.
    pub force: i64,
    pub loot: i64,
}

/// What each got beyond the part that its ships had in the attack, from the one
/// who brought most. (from, to, value)
pub fn beyond_the_own_part(fleets: &[JointFleet]) -> Vec<(i32, i32, i64)> {
    let mut players: Vec<JointFleet> = Vec::new();
    for fleet in fleets {
        match players
            .iter_mut()
            .find(|known| known.player == fleet.player)
        {
            Some(known) => {
                known.force = known.force.saturating_add(fleet.force);
                known.loot = known.loot.saturating_add(fleet.loot);
            }
            None => players.push(*fleet),
        }
    }
    let Some(strongest) = players.iter().max_by_key(|one| one.force).copied() else {
        return Vec::new();
    };
    let force: i128 = players.iter().map(|one| i128::from(one.force)).sum();
    let loot: i128 = players.iter().map(|one| i128::from(one.loot)).sum();
    if force <= 0 {
        return Vec::new();
    }
    players
        .iter()
        .filter(|one| one.player != strongest.player)
        .filter_map(|one| {
            let part = loot * i128::from(one.force) / force;
            let beyond = (i128::from(one.loot) - part).clamp(0, i128::from(i64::MAX)) as i64;
            // Whoever brings a fair part of the fleet may well carry more of it.
            let is_guest = i128::from(one.force) * 5 <= i128::from(strongest.force);
            (is_guest && beyond > 0).then_some((strongest.player, one.player, beyond))
        })
        .collect()
}

/// What passed on one way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Part {
    pub times: i64,
    pub value: i64,
}

/// What one account passed to another, by the way it took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Passed {
    /// In the order of [`Way::ALL`].
    pub parts: [Part; 8],
    /// All of it less what came back.
    pub balance_value: i64,
    pub daily_production_value: i64,
    pub sender_points: i64,
    pub receiver_points: i64,
    /// The two are in one alliance, or sent or sold each other something.
    pub know_each_other: bool,
}

impl Passed {
    fn sum(&self, counts: impl Fn(Way) -> bool) -> Part {
        let mut sum = Part::default();
        for (way, part) in Way::ALL.into_iter().zip(self.parts) {
            if counts(way) {
                sum.times += part.times;
                sum.value = sum.value.saturating_add(part.value);
            }
        }
        sum
    }

    /// In percent of what the giver produces in a day.
    fn percent(&self, value: i64) -> i64 {
        let net = i128::from(value.min(self.balance_value).max(0));
        (net * 100 / i128::from(self.daily_production_value.max(1))).min(1_000_000) as i64
    }

    /// Hardly anything came back.
    fn is_one_way(&self, value: i64) -> bool {
        self.balance_value >= value / 5 * 4
    }

    /// Nothing worth mentioning came back. Friends who take turns or try out battles
    /// are now and then ahead for two weeks, but not without any return.
    fn is_without_return(&self, value: i64) -> bool {
        self.balance_value >= value / 10 * 9
    }

    fn severity(&self, rule: &Rule, severity: i32) -> i32 {
        if self.receiver_points < self.sender_points {
            1
        } else {
            severity.min(rule.severity)
        }
    }

    fn evidence(&self, sum: Part, explanation: String) -> Value {
        json!({
            "explanation": explanation,
            "times": sum.times,
            "passedValue": sum.value,
            "balanceValue": self.balance_value,
            "dailyProductionValue": self.daily_production_value,
            "percentOfDailyProduction": self.percent(sum.value),
            "senderPoints": self.sender_points,
            "receiverPoints": self.receiver_points,
            "knowEachOther": self.know_each_other,
        })
    }
}

fn in_days(percent: i64) -> String {
    format!("{}.{} days", percent / 100, percent / 10 % 10)
}

fn days_of(rule: &Rule) -> i32 {
    rule.window_hours / 24
}

/// Whom of the two a finding is about. Whoever is robbed did nothing: such
/// battles speak at most about the one who gained by them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Giver,
    Taker,
}

impl Side {
    pub const ALL: [Self; 2] = [Self::Giver, Self::Taker];
}

fn counts(key: RuleKey, side: Side, way: Way, know_each_other: bool) -> bool {
    match (key, side) {
        (RuleKey::ArrangedBattles, Side::Giver) => {
            matches!(way, Way::HopelessAttack | Way::DebrisLeft)
        }
        // Being raided again and again by a stranger is nobody's fault but the raider's,
        // and the game allows it.
        (RuleKey::ArrangedBattles, Side::Taker) => way == Way::LeftToBeTaken && know_each_other,
        (RuleKey::JointAttacks, Side::Giver) => way == Way::JointAttack,
        (_, Side::Giver) => way != Way::LeftToBeTaken && (know_each_other || !way.is_battle()),
        (_, Side::Taker) => false,
    }
}

/// Battles between the same two players that one of them lost as if on purpose.
pub fn arranged_battles(rule: &Rule, side: Side, seen: &Passed) -> Option<Finding> {
    let sum = seen.sum(Way::is_battle);
    let percent = seen.percent(sum.value);
    // Between strangers it takes more: some players just lose again and again.
    let least = if seen.know_each_other {
        "min_battles"
    } else {
        "many_battles"
    };
    if sum.times < rule.param(least) || percent < rule.param("share_percent") {
        return None;
    }
    // Whoever passes by takes what lies there: a stranger who does says little about
    // the one who lost it.
    let attacks = seen.sum(|way| way == Way::HopelessAttack);
    let is_only_debris = attacks.times < rule.param(least)
        || seen.percent(attacks.value) < rule.param("share_percent");
    let severity = if !seen.know_each_other && is_only_debris {
        1
    } else if seen.is_without_return(sum.value) {
        seen.severity(rule, rule.severity)
    } else {
        seen.severity(rule, 2)
    };
    let mut reasons = Vec::new();
    for (way, part) in Way::ALL.into_iter().zip(seen.parts) {
        let reason = match way {
            Way::HopelessAttack => {
                "attacks lost nearly the whole fleet to a defender at least three times as strong, \
                 who lost next to nothing and collected the debris"
            }
            Way::LeftToBeTaken => {
                "attacks were announced for at least ten minutes while the attacked player was \
                 giving other orders and left the fleet or the stock where it was"
            }
            Way::DebrisLeft => {
                "times debris went to somebody who had no part in the battle, while the losers \
                 collected nothing"
            }
            _ => continue,
        };
        if part.times > 0 {
            reasons.push(format!("{} {reason}", part.times));
        }
    }
    let link = if seen.know_each_other {
        "The two know each other: they are in one alliance, or sent or sold each other something."
    } else {
        "Nothing else connects the two."
    };
    let who = match side {
        Side::Giver => "the same player gained by",
        Side::Taker => "this player gained by the same other one in",
    };
    let whose = match side {
        Side::Giver => "odd defeats of this one, worth",
        Side::Taker => "odd defeats, worth",
    };
    let explanation = format!(
        "In {} days {who} {} {whose} {} of the loser's \
         production: {}. {link} Bad luck, a mistake or a stronger enemy can look the \
         same, so a person has to look at the battle reports.",
        days_of(rule),
        sum.times,
        in_days(percent),
        reasons.join("; "),
    );
    Some(Finding {
        severity,
        evidence: seen.evidence(sum, explanation),
    })
}

/// Loot of joint attacks that always goes to the same guest.
pub fn joint_attacks(rule: &Rule, seen: &Passed) -> Option<Finding> {
    let sum = seen.sum(|way| way == Way::JointAttack);
    let percent = seen.percent(sum.value);
    if sum.times < rule.param("min_battles") || percent < rule.param("share_percent") {
        return None;
    }
    let explanation = format!(
        "In {} days one guest took more loot than its ships had earned in {} joint attacks of \
         this player, worth {} of the player's production, and never brought more than a fifth of \
         the fleet. Alliances do share like this. It matters if it only ever goes one way.",
        days_of(rule),
        sum.times,
        in_days(percent),
    );
    Some(Finding {
        severity: seen.severity(
            rule,
            if seen.is_without_return(sum.value) {
                3
            } else {
                2
            },
        ),
        evidence: seen.evidence(sum, explanation),
    })
}

/// A gift in several small parts, each on another way.
pub fn detours(rule: &Rule, seen: &Passed) -> Option<Finding> {
    let sum = seen.sum(|_| true);
    let percent = seen.percent(sum.value);
    let parts: Vec<(Way, Part)> = Way::ALL
        .into_iter()
        .zip(seen.parts)
        .filter(|(_, part)| part.value > 0 && part.value >= sum.value / 10)
        .collect();
    if (parts.len() as i64) < rule.param("min_ways") || percent < rule.param("share_percent") {
        return None;
    }
    let ways: Vec<String> = parts
        .iter()
        .map(|(way, part)| format!("{} worth {} {}", part.times, part.value, way.words()))
        .collect();
    let explanation = format!(
        "In {} days this player passed {} of production to the same account and got next to \
         nothing back, on {} different ways: {}. Friends help each other on several ways too, so \
         a person has to look.",
        days_of(rule),
        in_days(percent),
        parts.len(),
        ways.join(", "),
    );
    let mut evidence = seen.evidence(sum, explanation);
    evidence["ways"] = json!(parts.len());
    let is_plain = parts.len() > 2 && seen.is_one_way(sum.value);
    Some(Finding {
        severity: seen.severity(rule, if is_plain { 3 } else { 2 }),
        evidence,
    })
}

/// Something that went from one account to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gift {
    /// In microseconds.
    pub at: i64,
    pub from: i32,
    pub to: i32,
    pub value: i64,
    /// The battle it comes from, so that its parts count once. 0 for none.
    pub battle: i64,
}

/// So long after it came in, something passed on is still the same gift.
pub const PASSED_ON_WITHIN: i64 = 72 * 3_600 * 1_000_000;

/// What `middle` got from one player and passed on to another. `gifts` are all
/// that it got or gave, in order of time.
pub fn passed_through(middle: i32, gifts: &[Gift]) -> Vec<Gift> {
    let mut stock: Vec<Gift> = Vec::new();
    let mut passed = Vec::new();
    for gift in gifts {
        if gift.to == middle {
            stock.push(*gift);
            continue;
        }
        let mut left = gift.value;
        for source in &mut stock {
            if source.from == gift.to || gift.at - source.at > PASSED_ON_WITHIN || left == 0 {
                continue;
            }
            let part = source.value.min(left);
            source.value -= part;
            left -= part;
            if part > 0 {
                passed.push(Gift {
                    at: gift.at,
                    from: source.from,
                    to: gift.to,
                    value: part,
                    battle: 0,
                });
            }
        }
        stock.retain(|source| source.value > 0 && gift.at - source.at <= PASSED_ON_WITHIN);
    }
    passed
}

/// What went from one account to another through a third one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chain {
    pub times: i64,
    pub value: i64,
    /// All that the first one gave to anybody meanwhile.
    pub given_in_all: i64,
    pub daily_production_value: i64,
    pub sender_points: i64,
    pub receiver_points: i64,
    pub middle: i32,
}

pub fn chain(rule: &Rule, seen: &Chain) -> Option<Finding> {
    let percent =
        (i128::from(seen.value) * 100 / i128::from(seen.daily_production_value.max(1))) as i64;
    if seen.times < rule.param("min_times") || percent < rule.param("chain_percent") {
        return None;
    }
    // Whoever gives to a banker of the alliance reaches many. A detour has one end.
    let has_one_end = i128::from(seen.value) * 10 >= i128::from(seen.given_in_all) * 8;
    if !has_one_end {
        return None;
    }
    let severity = if seen.receiver_points < seen.sender_points {
        1
    } else {
        rule.severity.max(crate::CASE_SEVERITY)
    };
    let explanation = format!(
        "In {} days a third player passed on, within three days each time, what this player had \
         given: {} times, worth {} of production. Nearly everything this player gave away ended \
         at the same account. Whoever only wants to help sends it there directly.",
        days_of(rule),
        seen.times,
        in_days(percent),
    );
    Some(Finding {
        severity,
        evidence: json!({
            "explanation": explanation,
            "times": seen.times,
            "passedValue": seen.value,
            "percentOfDailyProduction": percent.min(1_000_000),
            "throughPlayerId": seen.middle,
            "senderPoints": seen.sender_points,
            "receiverPoints": seen.receiver_points,
        }),
    })
}

/// One of several accounts that give to the same one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feeder {
    pub player: i32,
    /// To the account in question, less what came back.
    pub value: i64,
    /// To anybody.
    pub given_in_all: i64,
    /// Between the first and the last gift, in days.
    pub days: i64,
    pub daily_production_value: i64,
    pub points: i64,
}

/// What the accounts gave that gave something to `one`, and what it kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fed {
    pub givers: Vec<Giver>,
    pub kept_percent: i64,
}

/// One who gave something, still without what the account itself is like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Giver {
    pub player: i32,
    /// To that one, less what came back.
    pub value: i64,
    pub given_in_all: i64,
    pub days: i64,
}

/// `around` returns all gifts from and to a player.
pub fn fed(
    one: i32,
    givers: &[i32],
    since: i64,
    until: i64,
    around: impl Fn(i32) -> Vec<Gift>,
) -> Fed {
    let sum = |gifts: &[Gift], counts: &dyn Fn(&Gift) -> bool| {
        gifts
            .iter()
            .filter(|gift| gift.at > since && gift.at <= until && counts(gift))
            .fold(0_i64, |sum, gift| sum.saturating_add(gift.value))
    };
    let mut givers = givers.to_vec();
    givers.sort_unstable();
    givers.dedup();
    let mine = around(one);
    let (got, given) = (
        sum(&mine, &|gift| gift.to == one),
        sum(&mine, &|gift| gift.from == one),
    );
    Fed {
        givers: givers
            .into_iter()
            .map(|giver| {
                let theirs = around(giver);
                let value = sum(&theirs, &|gift| gift.from == giver && gift.to == one)
                    - sum(&theirs, &|gift| gift.from == one && gift.to == giver);
                let moments = || {
                    theirs
                        .iter()
                        .filter(|gift| gift.from == giver && gift.to == one)
                        .filter(|gift| gift.at > since && gift.at <= until)
                        .map(|gift| gift.at)
                };
                let (first, last) = (moments().min(), moments().max());
                let apart = last.unwrap_or_default() - first.unwrap_or_default();
                Giver {
                    player: giver,
                    value: value.max(0),
                    given_in_all: sum(&theirs, &|gift| gift.from == giver),
                    days: apart / (24 * 3_600 * 1_000_000),
                }
            })
            .filter(|giver| giver.value > 0)
            .collect(),
        kept_percent: (i128::from(got.saturating_sub(given).max(0)) * 100 / i128::from(got.max(1)))
            as i64,
    }
}

/// Several accounts that live only to feed another one. About the one who is
/// fed. `kept` is what that one got from anybody and did not pass on.
pub fn feeders(
    rule: &Rule,
    fed_points: i64,
    fed_production: i64,
    kept_percent: i64,
    givers: &[Feeder],
) -> Option<Finding> {
    let feeding: Vec<&Feeder> = givers
        .iter()
        .filter(|giver| {
            giver.points < fed_points
                && giver.days >= rule.param("feeding_days")
                && i128::from(giver.value) * 10 >= i128::from(giver.given_in_all) * 9
                && i128::from(giver.value) * 100
                    >= i128::from(giver.daily_production_value.max(1))
                        * i128::from(rule.param("feeder_percent"))
        })
        .collect();
    let value = feeding
        .iter()
        .fold(0_i64, |sum, giver| sum.saturating_add(giver.value));
    let percent = (i128::from(value) * 100 / i128::from(fed_production.max(1))) as i64;
    if (feeding.len() as i64) < rule.param("min_feeders")
        || percent < rule.param("fed_percent")
        || kept_percent < 80
    {
        return None;
    }
    let explanation = format!(
        "In {} days {} weaker accounts each gave this one most of what they give away at all, \
         {} of its own production together, and it kept nearly all of it. An alliance that \
         supports its strongest member can look like this, so a person has to look at whether \
         these accounts play for themselves.",
        days_of(rule),
        feeding.len(),
        in_days(percent),
    );
    Some(Finding {
        severity: rule.severity.max(crate::CASE_SEVERITY),
        evidence: json!({
            "explanation": explanation,
            "feeders": feeding.len(),
            "feederPlayerIds": feeding.iter().map(|giver| giver.player).collect::<Vec<_>>(),
            "passedValue": value,
            "percentOfOwnProduction": percent.min(1_000_000),
            "keptPercent": kept_percent,
        }),
    })
}

/// Two accounts, as they are now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub daily_production_value: i64,
    pub sender_points: i64,
    pub receiver_points: i64,
    pub know_each_other: bool,
}

/// One gift out of what belongs to one event: loot and debris of a battle, or
/// a single gift.
struct Event {
    way: Way,
    battle: i64,
    value: i64,
}

/// Goes through what one account gave another, in order of time, and says when a
/// rule finds something. Looks at gifts after `after`; those until `covered` are
/// part of an earlier finding. It does not matter when somebody looks.
pub fn look_at_pair(
    rule: &Rule,
    side: Side,
    given: &[(Way, Gift)],
    returned: &[Gift],
    pair: Pair,
    after: i64,
    covered: Option<i64>,
) -> Vec<(i64, Finding)> {
    let window = i64::from(rule.window_hours) * 3_600 * 1_000_000;
    let least = i128::from(rule.param("min_battle_percent"))
        * i128::from(pair.daily_production_value)
        / 100;
    let mut covered = covered;
    let mut found = Vec::new();
    for (_, last) in given.iter().filter(|(_, gift)| gift.at > after) {
        if covered.is_some_and(|until| last.at <= until) {
            continue;
        }
        let since = covered.map_or(last.at - window, |until| until.max(last.at - window));
        let mut seen = Passed {
            parts: Default::default(),
            balance_value: 0,
            daily_production_value: pair.daily_production_value,
            sender_points: pair.sender_points,
            receiver_points: pair.receiver_points,
            know_each_other: pair.know_each_other,
        };
        let mut events: Vec<Event> = Vec::new();
        for (way, gift) in given {
            let is_meant = counts(rule.key, side, *way, pair.know_each_other);
            if !is_meant || gift.at <= since || gift.at > last.at {
                continue;
            }
            let known = events
                .iter_mut()
                .find(|one| gift.battle != 0 && (one.way, one.battle) == (*way, gift.battle));
            match known {
                Some(event) => event.value = event.value.saturating_add(gift.value),
                None => events.push(Event {
                    way: *way,
                    battle: gift.battle,
                    value: gift.value,
                }),
            }
        }
        for event in events {
            if rule.key == RuleKey::ArrangedBattles && i128::from(event.value) < least {
                continue;
            }
            let part = &mut seen.parts[event.way as usize];
            part.times += 1;
            part.value = part.value.saturating_add(event.value);
            seen.balance_value = seen.balance_value.saturating_add(event.value);
        }
        for gift in returned {
            // What came back until somebody looked counts as well.
            if gift.at > since {
                seen.balance_value = seen.balance_value.saturating_sub(gift.value);
            }
        }
        let finding = match rule.key {
            RuleKey::ArrangedBattles => arranged_battles(rule, side, &seen),
            RuleKey::JointAttacks => joint_attacks(rule, &seen),
            _ => detours(rule, &seen),
        };
        if let Some(finding) = finding {
            covered = Some(last.at);
            found.push((last.at, finding));
        }
    }
    found
}

/// The same for what one account gave another through `middle`. `all` is what
/// the first one gave to anybody.
pub fn look_at_chain(
    rule: &Rule,
    middle: i32,
    passed: &[Gift],
    all: &[Gift],
    pair: Pair,
    after: i64,
    covered: Option<i64>,
) -> Vec<(i64, Finding)> {
    let window = i64::from(rule.window_hours) * 3_600 * 1_000_000;
    let mut covered = covered;
    let mut found = Vec::new();
    for last in passed.iter().filter(|gift| gift.at > after) {
        if covered.is_some_and(|until| last.at <= until) {
            continue;
        }
        let since = covered.map_or(last.at - window, |until| until.max(last.at - window));
        let sum = |gifts: &[Gift], since: i64| {
            gifts
                .iter()
                .filter(|gift| gift.at > since && gift.at <= last.at)
                .fold((0, 0_i64), |(times, value), gift| {
                    (times + 1, value.saturating_add(gift.value))
                })
        };
        let (times, value) = sum(passed, since);
        let seen = Chain {
            times,
            value,
            // What it passed on came in up to three days earlier.
            given_in_all: sum(all, since - PASSED_ON_WITHIN).1,
            daily_production_value: pair.daily_production_value,
            sender_points: pair.sender_points,
            receiver_points: pair.receiver_points,
            middle,
        };
        if let Some(finding) = chain(rule, &seen) {
            covered = Some(last.at);
            found.push((last.at, finding));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600 * 1_000_000;

    fn gift(hour: i64, from: i32, to: i32, value: i64) -> Gift {
        Gift {
            at: hour * HOUR,
            from,
            to,
            value,
            battle: 0,
        }
    }

    const PAIR: Pair = Pair {
        daily_production_value: 100,
        sender_points: 2_000,
        receiver_points: 9_000,
        know_each_other: true,
    };

    #[test]
    fn only_odd_battles_count() {
        let suicide = Battle {
            attacker_had: 1_000,
            attacker_lost: 1_000,
            defender_had: 50_000,
            defender_lost: 10,
            ..Battle::default()
        };
        assert_eq!(arranged(&suicide), Some(Way::HopelessAttack));
        let raid = Battle {
            attacker_had: 1_000,
            attacker_lost: 0,
            defender_had: 100,
            defender_lost: 100,
            warning: 1_800,
            defender_was_there: true,
        };
        assert_eq!(arranged(&raid), Some(Way::LeftToBeTaken));
        for normal in [
            Battle {
                defender_was_there: false,
                ..raid
            },
            Battle {
                warning: 60,
                ..raid
            },
            Battle {
                attacker_lost: 200,
                ..raid
            },
            Battle {
                defender_had: 1_500,
                ..suicide
            },
            Battle {
                defender_lost: 300,
                ..suicide
            },
        ] {
            assert_eq!(arranged(&normal), None, "{normal:?}");
        }
    }

    #[test]
    fn a_guest_gets_more_than_its_ships_earned() {
        let fleet = |player, force, loot| JointFleet {
            player,
            force,
            loot,
        };
        let fleets = [fleet(1, 900, 100), fleet(2, 60, 800), fleet(2, 40, 0)];
        assert_eq!(beyond_the_own_part(&fleets), [(1, 2, 710)]);
        // Two who both fight share as they like.
        assert_eq!(
            beyond_the_own_part(&[fleet(1, 600, 0), fleet(2, 400, 900)]),
            []
        );
        assert_eq!(beyond_the_own_part(&[]), []);
        assert_eq!(beyond_the_own_part(&[fleet(1, 0, 5)]), []);
    }

    fn battles(count: i64, pair: Pair) -> Vec<(i64, Finding)> {
        let rule = Rule::default_for(RuleKey::ArrangedBattles);
        let given: Vec<(Way, Gift)> = (0..count)
            .map(|index| (Way::HopelessAttack, gift(100 + index * 24, 1, 2, 90)))
            .collect();
        look_at_pair(&rule, Side::Giver, &given, &[], pair, 0, None)
    }

    #[test]
    fn whoever_is_robbed_is_never_accused() {
        let strangers = Pair {
            know_each_other: false,
            ..PAIR
        };
        let robbed: Vec<(Way, Gift)> = (0..12)
            .map(|index| (Way::LeftToBeTaken, gift(100 + index * 24, 1, 2, 200)))
            .collect();
        let mut fights_back = robbed.clone();
        fights_back.push((Way::HopelessAttack, gift(400, 1, 2, 200)));
        for key in [RuleKey::ArrangedBattles, RuleKey::Detours] {
            let rule = Rule::default_for(key);
            for given in [&robbed, &fights_back] {
                for pair in [PAIR, strangers] {
                    let look = |side| look_at_pair(&rule, side, given, &[], pair, 0, None);
                    assert!(look(Side::Giver).is_empty(), "{key:?} {pair:?}");
                    let raider = look(Side::Taker);
                    let is_odd = key == RuleKey::ArrangedBattles && pair.know_each_other;
                    assert_eq!(!raider.is_empty(), is_odd, "{key:?} {pair:?}");
                    if is_odd {
                        let words = raider[0].1.evidence["explanation"].as_str().unwrap();
                        assert!(words.contains("this player gained"), "{words}");
                    }
                }
            }
        }
    }

    #[test]
    fn battles_with_something_in_return_are_a_note() {
        let rule = Rule::default_for(RuleKey::ArrangedBattles);
        let lost: Vec<(Way, Gift)> = (0..4)
            .map(|index| (Way::HopelessAttack, gift(100 + index * 24, 1, 2, 100)))
            .collect();
        let back = [gift(101, 2, 1, 60)];
        let found = look_at_pair(&rule, Side::Giver, &lost, &back, PAIR, 0, None);
        assert!(!found.is_empty() && found.iter().all(|(_, one)| one.severity == 2));
    }

    #[test]
    fn debris_that_a_stranger_collects_is_only_a_note() {
        let rule = Rule::default_for(RuleKey::ArrangedBattles);
        let left: Vec<(Way, Gift)> = (0..9)
            .map(|index| (Way::DebrisLeft, gift(100 + index * 24, 1, 2, 90)))
            .collect();
        let look = |know_each_other| {
            let pair = Pair {
                know_each_other,
                ..PAIR
            };
            look_at_pair(&rule, Side::Giver, &left, &[], pair, 0, None)
        };
        assert!(look(false).iter().all(|(_, one)| one.severity == 1));
        assert_eq!(look(true)[0].1.severity, 3);
    }

    #[test]
    fn four_arranged_battles_between_two_who_know_each_other_are_for_staff() {
        assert!(battles(3, PAIR).is_empty());
        let found = battles(4, PAIR);
        assert_eq!(found[0].1.severity, 3);
        let words = found[0].1.evidence["explanation"].as_str().unwrap();
        assert!(
            words.contains("4 attacks lost nearly the whole fleet") && words.contains("3.6 days"),
            "{words}"
        );
        let strangers = Pair {
            know_each_other: false,
            ..PAIR
        };
        assert!(battles(4, strangers).is_empty());
        // Loot and debris of one battle are one battle.
        let rule = Rule::default_for(RuleKey::ArrangedBattles);
        let parts: Vec<(Way, Gift)> = (0..9)
            .map(|index| {
                let part = Gift {
                    battle: 1 + index / 3,
                    ..gift(100 + index * 10, 1, 2, 100)
                };
                (Way::LeftToBeTaken, part)
            })
            .collect();
        assert!(look_at_pair(&rule, Side::Taker, &parts, &[], PAIR, 0, None).is_empty());
        assert_eq!(battles(5, strangers)[0].1.severity, 3);
        let weaker = Pair {
            receiver_points: 100,
            ..PAIR
        };
        assert_eq!(battles(4, weaker)[0].1.severity, 1);
    }

    #[test]
    fn small_parts_on_several_ways_are_one_gift_unless_they_come_back() {
        let rule = Rule::default_for(RuleKey::Detours);
        let given: Vec<(Way, Gift)> = (0..14)
            .map(|day| {
                let way = if day % 2 == 0 { Way::Trade } else { Way::Depot };
                (way, gift(100 + day * 24, 1, 2, 40))
            })
            .collect();
        let found = look_at_pair(&rule, Side::Giver, &given, &[], PAIR, 0, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.evidence["ways"], 2);
        let back = [gift(420, 2, 1, 400)];
        assert!(look_at_pair(&rule, Side::Giver, &given, &back, PAIR, 0, None).is_empty());
        let one_way: Vec<_> = given
            .iter()
            .map(|(_, gift)| (Way::Transport, *gift))
            .collect();
        assert!(look_at_pair(&rule, Side::Giver, &one_way, &[], PAIR, 0, None).is_empty());
    }

    #[test]
    fn a_player_in_between_does_not_hide_a_gift() {
        let mut gifts = Vec::new();
        for round in 0..4 {
            gifts.push(gift(100 + round * 48, 1, 5, 150));
            gifts.push(gift(110 + round * 48, 5, 2, 140));
        }
        let passed = passed_through(5, &gifts);
        assert_eq!(passed.iter().map(|gift| gift.value).sum::<i64>(), 560);
        assert!(passed.iter().all(|gift| (gift.from, gift.to) == (1, 2)));
        let all: Vec<Gift> = gifts
            .iter()
            .filter(|gift| gift.from == 1)
            .copied()
            .collect();
        let rule = Rule::default_for(RuleKey::Detours);
        let found = look_at_chain(&rule, 5, &passed, &all, PAIR, 0, None);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].1.severity, &found[0].1.evidence["throughPlayerId"]),
            (3, &json!(5))
        );
        // Whoever gives to others as well helps an alliance.
        let mut helper = all.clone();
        helper.push(gift(120, 1, 7, 900));
        assert!(look_at_chain(&rule, 5, &passed, &helper, PAIR, 0, None).is_empty());
        // What lay there for a week is nobody's gift any more, nor what goes back.
        let late = [gift(0, 1, 5, 100), gift(100, 5, 2, 100)];
        assert!(passed_through(5, &late).is_empty());
        let back = [gift(0, 1, 5, 100), gift(10, 5, 1, 100)];
        assert!(passed_through(5, &back).is_empty());
    }

    #[test]
    fn accounts_that_only_feed_another_are_seen_together() {
        let rule = Rule::default_for(RuleKey::Detours);
        let smurf = Feeder {
            player: 1,
            value: 400,
            given_in_all: 400,
            days: 12,
            daily_production_value: 100,
            points: 1_000,
        };
        let look = |givers: &[Feeder], kept| feeders(&rule, 9_000, 300, kept, givers);
        assert_eq!(look(&[smurf; 3], 100).unwrap().severity, 3);
        assert_eq!(look(&[smurf; 2], 100), None);
        assert_eq!(look(&[smurf; 3], 50), None, "a banker passes it on");
        for honest in [
            Feeder {
                points: 10_000,
                ..smurf
            },
            Feeder {
                given_in_all: 900,
                ..smurf
            },
            Feeder { days: 6, ..smurf },
            Feeder {
                daily_production_value: 1_000,
                ..smurf
            },
        ] {
            assert_eq!(look(&[honest; 5], 100), None, "{honest:?}");
        }
    }

    #[test]
    fn extreme_values_do_not_overflow() {
        let huge = [(Way::Trade, gift(1, 1, 2, i64::MAX)); 3];
        let more = [(Way::Depot, gift(1, 1, 2, i64::MAX)); 3];
        let rule = Rule::default_for(RuleKey::Detours);
        let pair = Pair {
            daily_production_value: 0,
            ..PAIR
        };
        let given = [huge, more].concat();
        let found = look_at_pair(&rule, Side::Giver, &given, &[], pair, 0, None);
        assert_eq!(found.len(), 1);
        let battle = Battle {
            attacker_had: i64::MAX,
            attacker_lost: i64::MAX,
            defender_had: i64::MAX,
            ..Battle::default()
        };
        assert_eq!(arranged(&battle), None);
        let one = JointFleet {
            player: 1,
            force: i64::MAX,
            loot: i64::MAX,
        };
        beyond_the_own_part(&[one, one, JointFleet { player: 2, ..one }]);
    }
}
