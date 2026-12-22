//! The policy document and its checks.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const POLICY_FORMAT: u32 = 1;
const MAX_RULES: usize = 200;
const MAX_ENTRIES: usize = 200;
const MAX_TEXT: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Server {
    Player,
    Staff,
}

impl Server {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Player => "player",
            Self::Staff => "staff",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    Allow,
    Deny,
    NeedsApproval,
}

/// The whole policy. Deny wins over needs-approval, and that over allow. What
/// no rule mentions is denied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    pub format: u32,
    /// A server that is off refuses everything at once.
    pub servers: Servers,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Servers {
    pub player: bool,
    pub staff: bool,
    /// Whether clients may ask players of the player server for access. Off,
    /// it stops the access they already have, too; tokens that players made
    /// themselves go on. On in documents from before it existed.
    #[serde(default = "yes")]
    pub oauth: bool,
}

/// An empty list stands for everything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    /// Appears in the audit log and in the test tool.
    pub id: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub effect: Effect,
    #[serde(default)]
    pub servers: Vec<Server>,
    /// `player` on the player server, names of staff roles on the staff server.
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub people: Vec<Person>,
    /// Names that clients give themselves. Good for telling well-behaved
    /// clients apart, not for keeping anybody out.
    #[serde(default)]
    pub clients: Vec<String>,
    /// Exact names, or a beginning followed by `*`.
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub universes: Vec<i64>,
    /// All of them must hold. An argument that was not given, or has another
    /// type, never satisfies an allow rule and always satisfies the others.
    #[serde(default)]
    pub arguments: Vec<ArgumentLimit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<TimeWindow>,
    /// Only for allow rules. Of several matching allow rules the first one
    /// counts, with its rates.
    #[serde(default)]
    pub rates: Vec<Rate>,
}

/// Account numbers repeat between shards, so a person is both numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Person {
    pub universe_id: i64,
    pub user_id: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArgumentLimit {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_of: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<usize>,
}

/// All times are UTC.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimeWindow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_before_unix: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after_unix: Option<i64>,
    /// `mon` to `sun`. A window over midnight belongs to the day it starts on.
    #[serde(default)]
    pub days: Vec<Day>,
    /// `HH:MM`, both or neither. The end is not included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rate {
    pub calls: u32,
    pub seconds: u32,
    #[serde(default)]
    pub per: RatePer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RatePer {
    #[default]
    Person,
    Token,
    /// All callers of the rule together.
    Everyone,
}

fn yes() -> bool {
    true
}

/// What is wrong with a document, for the person editing it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// The rule, or empty for the document itself.
    pub rule: String,
    pub field: &'static str,
    pub code: &'static str,
}

impl Policy {
    /// Nothing is allowed. Stands in for a policy that cannot be read.
    pub fn closed() -> Self {
        Self {
            format: POLICY_FORMAT,
            servers: Servers {
                player: false,
                staff: false,
                oauth: false,
            },
            rules: Vec::new(),
        }
    }

    /// Reads a stored document. One that breaks a rule is not used at all.
    pub fn read(document: &Value) -> Result<Self, String> {
        let policy = Self::deserialize(document).map_err(|error| error.to_string())?;
        match policy.problems().first() {
            None => Ok(policy),
            Some(problem) => Err(format!(
                "rule {:?}, {}: {}",
                problem.rule, problem.field, problem.code
            )),
        }
    }

    pub fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut whole = |field, code| {
            problems.push(Problem {
                rule: String::new(),
                field,
                code,
            })
        };
        if self.format != POLICY_FORMAT {
            whole("format", "unknown_format");
        }
        if self.rules.len() > MAX_RULES {
            whole("rules", "too_many");
        }
        let mut ids = BTreeSet::new();
        for rule in &self.rules {
            let mut found = rule.problems();
            if !ids.insert(rule.id.as_str()) {
                found.push(("id", "duplicate"));
            }
            problems.extend(found.into_iter().map(|(field, code)| Problem {
                rule: rule.id.clone(),
                field,
                code,
            }));
        }
        problems
    }

    /// Names that match nothing, most likely misspelt. A misspelt deny rule
    /// would silently protect nothing, so a new version must not have any.
    pub fn unknown_names(
        &self,
        tools: &[(Server, &str)],
        roles: &BTreeSet<String>,
    ) -> Vec<Problem> {
        let mut problems = Vec::new();
        for rule in &self.rules {
            let mut unknown = |field| {
                problems.push(Problem {
                    rule: rule.id.clone(),
                    field,
                    code: "matches_nothing",
                })
            };
            for pattern in &rule.tools {
                if !tools.iter().any(|(server, name)| {
                    (rule.servers.is_empty() || rule.servers.contains(server))
                        && name_matches(pattern, name)
                }) {
                    unknown("tools");
                }
            }
            if rule.roles.iter().any(|role| !roles.contains(role)) {
                unknown("roles");
            }
        }
        problems
    }
}

impl Rule {
    fn problems(&self) -> Vec<(&'static str, &'static str)> {
        let mut problems = Vec::new();
        let mut check = |good: bool, field, code| {
            if !good {
                problems.push((field, code));
            }
        };
        check(
            (1..=60).contains(&self.id.len())
                && self
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "id",
            "must_be_lower_case_letters_digits_and_dashes",
        );
        check(
            self.description.chars().count() <= 500,
            "description",
            "too_long",
        );
        for (field, count) in [
            ("roles", self.roles.len()),
            ("people", self.people.len()),
            ("clients", self.clients.len()),
            ("tools", self.tools.len()),
            ("universes", self.universes.len()),
            ("arguments", self.arguments.len()),
            ("rates", self.rates.len()),
        ] {
            check(count <= MAX_ENTRIES, field, "too_many");
        }
        for (field, texts) in [
            ("roles", &self.roles),
            ("clients", &self.clients),
            ("tools", &self.tools),
        ] {
            check(
                texts
                    .iter()
                    .all(|text| (1..=MAX_TEXT).contains(&text.chars().count())),
                field,
                "bad_length",
            );
        }
        check(
            self.tools
                .iter()
                .all(|tool| !tool[..tool.len().saturating_sub(1)].contains('*')),
            "tools",
            "star_only_at_the_end",
        );
        for limit in &self.arguments {
            check(!limit.name.is_empty(), "arguments", "name_missing");
            check(
                limit.min.is_some()
                    || limit.max.is_some()
                    || limit.one_of.is_some()
                    || limit.max_length.is_some(),
                "arguments",
                "says_nothing",
            );
            check(
                !matches!((limit.min, limit.max), (Some(min), Some(max)) if min > max),
                "arguments",
                "min_above_max",
            );
        }
        if let Some(time) = &self.time {
            check(
                time.from.is_some() == time.until.is_some(),
                "time",
                "from_and_until_belong_together",
            );
            let clock =
                |text: &Option<String>| text.as_deref().is_none_or(|t| minutes(t).is_some());
            check(
                clock(&time.from) && clock(&time.until),
                "time",
                "must_be_hh_mm",
            );
            check(
                time.from.is_none() || time.from != time.until,
                "time",
                "empty_window",
            );
            check(
                !matches!((time.not_before_unix, time.not_after_unix), (Some(a), Some(b)) if a >= b),
                "time",
                "ends_before_it_starts",
            );
        }
        check(
            self.rates.is_empty() || self.effect == Effect::Allow,
            "rates",
            "only_for_allow",
        );
        check(
            self.rates.iter().all(|rate| {
                (1..=10_000).contains(&rate.calls) && (1..=86_400).contains(&rate.seconds)
            }),
            "rates",
            "out_of_range",
        );
        problems
    }
}

/// Minutes since midnight of `HH:MM`.
pub(crate) fn minutes(text: &str) -> Option<i64> {
    let (hours, minutes) = text.split_once(':')?;
    let number = |part: &str, limit: i64| {
        (part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse::<i64>().ok())
            .flatten()
            .filter(|value| *value < limit)
    };
    Some(number(hours, 24)? * 60 + number(minutes, 60)?)
}

pub(crate) fn name_matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(beginning) => name.starts_with(beginning),
        None => pattern == name,
    }
}
