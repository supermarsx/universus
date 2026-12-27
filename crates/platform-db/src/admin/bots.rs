//! Computer players, made and kept by staff (BOT-003, BOT-010).

use adapter_provider_bot::Personality;
use deadpool_postgres::Object;
use rand::seq::SliceRandom;
use rand::Rng;
use serde_json::{json, Value};

use super::settings::set;
use super::{Done, Work};
use crate::bots::BOT_MARK;
use crate::gameplay::RegistrationDetails;
use crate::{
    AccountCreateError, AccountCreateInput, Database, RegistrationUniverseError, StaffError,
    StaffTarget,
};

/// More are made by asking again. Registrations wait for each other, so people
/// who sign up meanwhile wait for one of these requests, not for all of them.
pub const MAX_BOTS_PER_REQUEST: i32 = 50;
pub const MAX_BOT_ACTIONS_PER_HOUR: i16 = 30;

// A mix of nicknames, initials and ordinary online aliases. Keep the
// admin autofill pool in sync (bot_names.test.mjs checks both).
const NAMES: &[&str] = &[
    "marlowe",
    "niko",
    "Emi",
    "Huxley",
    "julian",
    "Kairos",
    "lumi",
    "Mila",
    "lenny",
    "Tomas",
    "Rafi",
    "leonie",
    "Mari",
    "Theo",
    "Nora",
    "Gus",
    "Adri",
    "Luna",
    "Darcy",
    "Liv",
    "Olli",
    "Afonso",
    "Matteo",
    "Enzo",
    "Ines",
    "Tessa",
    "Linus",
    "mara",
    "Petra",
    "Luca",
    "Aria",
    "otto",
    "Roo",
    "fynn",
    "Cleo",
    "Salma",
    "Kaz",
    "Mina",
    "Hugo",
    "Noemi",
    "Rika",
    "Robin",
    "Simao",
    "alma",
    "Sol",
    "Ravi",
    "isa",
    "Bea",
    "Ren",
    "Jojo",
    "Alix",
    "Kimi",
    "Timo",
    "Chiara",
    "Leon",
    "Zeca",
    "Paolo",
    "Willow",
    "Maya",
    "Esme",
    "HugoL",
    "Janne",
    "ash_C",
    "DaniK",
    "JessT",
    "RileyJ",
    "LouB",
    "LeoM",
    "MaxP",
    "joao_v",
    "ana_s",
    "kira_m",
    "luis_f",
    "FinnR",
    "NicoG",
    "benji",
    "Maxie",
    "Sammy",
    "RoRo",
    "Benny",
    "Tobi",
    "Mocha",
    "koala",
    "gazpacho",
    "sundaze",
    "lowkey",
    "stargazer",
    "Raincheck",
    "Daydream",
    "paperplane",
    "Hazel",
    "minttea",
    "Firefly",
    "walnut",
    "luckycat",
    "overcast",
    "peachy",
    "hiAgain",
    "pixeljam",
    "moonlit",
    "SeaGlass",
    "NightOwl",
    "sundial",
    "stillawake",
    "Driftwood",
    "autumnleaf",
    "littlebear",
    "offbeat",
    "lowtide",
    "noodler",
    "SlowMo",
    "Matcha",
    "softserve",
    "Sunbeam",
    "reverb",
    "sleepyhead",
    "denim",
    "Orbiter",
    "JazzHands",
    "Marzipan",
    "rainyday",
    "Northbound",
    "Zigzag",
    "Pepper",
    "JuneBug",
    "deepBlue",
    "Sketchbook",
    "Waffle",
    "afterhours",
    "teacup",
    "Daybreak",
    "sleepyfox",
    "corgi",
    "SpaceCadet",
    "Bluejay",
    "RiverRun",
    "hazelnut",
    "GreenTea",
    "BitByBit",
    "almostthere",
    "Birch",
    "mellow",
    "SundayClub",
    "warmcoffee",
    "lostsock",
    "rooftops",
    "OddOneOut",
    "CherryPie",
    "PandaBear",
    "MoonCake",
    "Jazzcat",
    "mango",
    "icedcoffee",
    "QuickDraw",
    "lateagain",
    "justpassing",
    "wildflower",
    "figjam",
    "Starling",
    "Marbles",
    "Afterglow",
    "cloudyday",
    "PocketLint",
    "seafoam",
    "touchgrass",
    "catnap",
    "Toastie",
    "quietstorm",
    "DayTrip",
    "Skywatch",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotScope {
    All,
    Universe(i64),
    One(i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBots {
    /// Optional handle stems, in creation order.
    pub usernames: Vec<String>,
    /// Offset between consecutive start times, modulo 24.
    pub stagger_hours: i16,
    /// `None` spreads them over all personalities.
    pub personality: Option<String>,
    pub difficulty: i16,
    /// Hour of the day in UTC.
    pub active_from_hour: i16,
    pub active_hours: i16,
    pub actions_per_hour: i16,
    pub show_badge: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotChange {
    pub personality: Option<String>,
    pub difficulty: Option<i16>,
    pub active_from_hour: Option<i16>,
    pub active_hours: Option<i16>,
    pub actions_per_hour: Option<i16>,
    pub show_badge: Option<bool>,
}

impl BotScope {
    pub(super) async fn target(&self, client: &Object) -> Result<StaffTarget, StaffError> {
        Ok(match self {
            Self::All => StaffTarget::platform("bots", "all"),
            Self::Universe(id) => StaffTarget::in_universe(*id, "universe", id, None),
            Self::One(user_id) => {
                let row = client
                    .query_opt(
                        "SELECT account.universe_id FROM bots AS bot
                         JOIN users AS account ON account.id = bot.user_id
                         WHERE bot.user_id = $1 AND bot.state <> 'removed'",
                        &[user_id],
                    )
                    .await?
                    .ok_or(StaffError::NotFound)?;
                StaffTarget::in_universe(row.get("universe_id"), "bot", user_id, Some(*user_id))
            }
        })
    }

    fn describe(self) -> Value {
        match self {
            Self::All => json!("all"),
            Self::Universe(id) => json!({"universeId": id}),
            Self::One(id) => json!({"botId": id}),
        }
    }
}

fn check_personality(name: &Option<String>) -> Result<(), StaffError> {
    match name {
        Some(name) if Personality::parse(name).is_none() => Err(StaffError::Invalid("personality")),
        _ => Ok(()),
    }
}

fn check(value: Option<i16>, least: i16, most: i16, name: &'static str) -> Result<(), StaffError> {
    match value {
        Some(value) if !(least..=most).contains(&value) => Err(StaffError::Invalid(name)),
        _ => Ok(()),
    }
}

fn validate(change: &BotChange) -> Result<(), StaffError> {
    check_personality(&change.personality)?;
    check(change.difficulty, 1, 10, "difficulty")?;
    check(change.active_from_hour, 0, 23, "active_from_hour")?;
    check(change.active_hours, 1, 24, "active_hours")?;
    check(
        change.actions_per_hour,
        1,
        MAX_BOT_ACTIONS_PER_HOUR,
        "actions_per_hour",
    )
}

// Positive bigint identifiers take at most 13 base-36 digits. Together
// with two delimiters, a 16-character stem and BOT_MARK this fits 50.
fn compact(mut n: i64) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit((n % 36) as u32, 36).unwrap());
        n /= 36;
        if n == 0 {
            return digits.into_iter().rev().collect();
        }
    }
}

// End the stem at a non-digit. Reading from the right then gives the
// universe (letters, empty for universe 1) and the local sequence (digits).
// Reorder each hundred with a permutation so a batch is not visibly numbered.
fn bot_username(stem: &str, universe_id: i64, number: i64) -> String {
    let n = number as u64 - 1;
    let tag = n / 100 * 100 + (n % 100 * 37 + 53) % 100;
    let mut universe = universe_id - 1;
    let mut letters = String::new();
    while universe > 0 {
        universe -= 1;
        letters.push(char::from(b'a' + (universe % 26) as u8));
        universe /= 26;
    }
    // A literal trailing underscore is doubled so even the stems
    // "niko7" and "niko7_" have different visible prefixes.
    let join = if stem.ends_with(|c: char| c.is_ascii_digit() || c == '_') {
        "_"
    } else {
        ""
    };
    let name = format!("{stem}{join}{tag}{letters}{BOT_MARK}");
    if name.len() <= 50 {
        name
    } else {
        // Only near bigint limits. No natural handle contains a hyphen.
        format!(
            "{stem}-{}_{seq}{BOT_MARK}",
            compact(universe_id),
            seq = compact(number)
        )
    }
}

// Combine ordinary names, initials and nicknames. Match the editor's
// generator; the uniqueness suffix still comes from the database sequence.
const BOT_ENDINGS: &[&str] = &[
    "Vega", "Ash", "Kim", "Bell", "Park", "Fox", "Quinn", "Patel", "Chen", "Val", "Lee", "Costa",
    "Hill", "Tan", "Cruz", "Silva", "Gray", "Tran", "Diaz", "Reed", "Oak", "Wolfe", "Novak",
    "Singh", "Lane", "Bellamy", "Wren", "Moss", "Hayes", "Stone", "Finn", "King", "Li", "Santos",
    "Cole", "Ward", "Yang", "West", "Seo", "Mori", "Lopez", "Ruiz", "Price", "Flo", "Lin",
    "Tanaka", "Kay", "Ray", "Mai", "Tate", "Ng", "Taylor", "Wise", "Ito", "Green", "Martin",
    "Rosa", "Banks", "Choi", "Evans", "Wynn", "Soto", "Sands", "Lau", "Maia", "Birch", "Sky",
    "Ross", "Woods", "Snow", "Pike", "Day", "Rose", "Hart", "Cade", "Mills", "Blair", "Miles",
    "Lark", "Wolf", "Kai", "Frost", "Dawn", "Page", "Grey", "North", "Knox", "Drew", "Knight",
    "Gale", "Beau", "Rin", "Star", "Moon", "Sol", "Rye", "Lake", "Hale", "Yoon", "Emma", "Pace",
    "Blake", "Lou", "Max", "Noir", "Brooks", "Webb", "Rivers", "Wood", "Chan", "Wilder", "Night",
    "Watts", "Paz", "Klein", "Nash", "Hood", "Holt", "Cloud", "Winter",
];

fn automatic_handles<R: Rng + ?Sized>(rng: &mut R, custom: &[String], count: usize) -> Vec<String> {
    let mut taken: std::collections::HashSet<_> = custom
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut result = custom.to_vec();
    // Bound attempts even with a repeated random draw or a very full batch.
    for _ in 0..count * 4 {
        if result.len() >= count {
            break;
        }
        let stem = NAMES.choose(rng).unwrap();
        let tail = BOT_ENDINGS.choose(rng).unwrap();
        let name = match rng.gen_range(0..8) {
            0 | 1 => stem.to_string(),
            2 => format!("{stem}{}", &tail[..1]),
            3 => format!(
                "{}_{}",
                stem.to_ascii_lowercase(),
                tail.to_ascii_lowercase()
            ),
            4 => format!("{}_{}", stem.to_ascii_lowercase(), &tail[..1]),
            5 => format!("{}{}", &stem[..1], tail),
            _ => format!("{stem}{tail}"),
        };
        if handle(&name) && taken.insert(name.to_ascii_lowercase()) {
            result.push(name);
        }
    }
    for &name in NAMES {
        if result.len() >= count {
            break;
        }
        if handle(name) && taken.insert(name.to_ascii_lowercase()) {
            result.push(name.into());
        }
    }
    result
}

fn handle(name: &str) -> bool {
    (3..=16).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && !crate::reserved_player_name(name)
}

/// Makes ordinary accounts, through the function that signs up people, and
/// marks them. Nobody knows a password for them, because there is none.
pub(super) async fn create(
    work: &Work<'_>,
    universe_id: i64,
    count: i32,
    settings: &NewBots,
) -> Result<Done, StaffError> {
    if !(1..=MAX_BOTS_PER_REQUEST).contains(&count) {
        return Err(StaffError::Invalid("count"));
    }
    check(Some(settings.stagger_hours), 0, 23, "stagger_hours")?;
    let mut seen = std::collections::HashSet::new();
    if settings.usernames.len() > count as usize
        || settings
            .usernames
            .iter()
            .any(|name| !handle(name) || !seen.insert(name.to_ascii_lowercase()))
    {
        return Err(StaffError::Invalid("usernames"));
    }
    validate(&BotChange {
        personality: settings.personality.clone(),
        difficulty: Some(settings.difficulty),
        active_from_hour: Some(settings.active_from_hour),
        active_hours: Some(settings.active_hours),
        actions_per_hour: Some(settings.actions_per_hour),
        show_badge: Some(settings.show_badge),
    })?;
    let handles = automatic_handles(&mut rand::thread_rng(), &settings.usernames, count as usize);
    let mut stems = handles.iter().map(String::as_str);
    let mut created = Vec::new();
    let first = rand::thread_rng().gen_range(0..Personality::ALL.len());
    for index in first..first + count.unsigned_abs() as usize {
        let secret = format!("{:032x}", rand::random::<u128>());
        let account = Database::register_account_in(
            work.transaction,
            AccountCreateInput {
                // Until the next statement. No name of a person contains a ~.
                username: format!("bot~{secret}"),
                email: format!("bot-{secret}@bots.invalid"),
                password_hash: "!bot!".to_string(),
            },
            Some(universe_id),
            &RegistrationDetails::default(),
        )
        .await
        .map_err(|error| match error {
            AccountCreateError::RegistrationRefused(RegistrationUniverseError::Database(cause))
            | AccountCreateError::Database(cause) => StaffError::Database(cause),
            AccountCreateError::RegistrationRefused(_) => {
                StaffError::Conflict("registration_closed")
            }
            AccountCreateError::UniverseFull => StaffError::Conflict("universe_full"),
            AccountCreateError::Duplicate => StaffError::Busy("a bot name was taken".to_string()),
        })?;
        let user_id: i32 = account
            .id
            .parse()
            .map_err(|_| StaffError::Database("invalid created account id".to_string()))?;
        let offset = index - first;
        let start = (settings.active_from_hour + settings.stagger_hours * offset as i16) % 24;
        let stem = stems.next().ok_or(StaffError::Invalid("usernames"))?;
        // Keep both the shard-independent universe and local sequence in
        // every handle, even when two simultaneous batches use the same list.
        let number: i64 = work
            .transaction
            .query_one("SELECT nextval('bot_number_seq')", &[])
            .await?
            .get(0);
        let mut name = bot_username(stem, universe_id, number);
        if !settings.show_badge {
            name.truncate(name.len() - BOT_MARK.len());
        }
        if crate::reserved_player_name(name.trim_end_matches(BOT_MARK)) {
            return Err(StaffError::Invalid("usernames"));
        }
        work.transaction.execute(
            "UPDATE users SET username = $2, is_bot = TRUE, show_bot_badge = $3, email_verified = TRUE WHERE id = $1",
            &[&user_id, &name, &settings.show_badge],
        ).await.map_err(bot_name_error)?;
        let personality = match &settings.personality {
            Some(name) => name.as_str(),
            None => Personality::ALL[index % Personality::ALL.len()].as_str(),
        };
        // Stagger the first decisions within one worker poll. The normal
        // pace and active window still govern subsequent play.
        work.transaction
            .execute(
                "INSERT INTO bots
                    (user_id, personality, difficulty, seed, active_from_hour, active_hours,
                     actions_per_hour, created_by, next_turn_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                         now() + random() * INTERVAL '30 seconds')",
                &[
                    &user_id,
                    &personality,
                    &settings.difficulty,
                    &rand::random::<i64>(),
                    &start,
                    &settings.active_hours,
                    &settings.actions_per_hour,
                    &work.staff_id,
                ],
            )
            .await?;
        created.push(json!({"id": user_id, "username": name, "personality": personality, "activeFromHour": start}));
    }
    Ok(Done::new(
        Value::Null,
        json!({"universeId": universe_id, "bots": created}),
    ))
}

fn bot_name_error(error: tokio_postgres::Error) -> StaffError {
    if error.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION) {
        StaffError::Conflict("username_taken")
    } else {
        error.into()
    }
}

const FACTS: &str = "jsonb_build_object(
    'personality', personality, 'difficulty', difficulty, 'activeFromHour', active_from_hour,
    'activeHours', active_hours, 'actionsPerHour', actions_per_hour,
    'showBadge', (SELECT show_bot_badge FROM users WHERE id = bots.user_id))";

pub(super) async fn configure(
    work: &Work<'_>,
    user_id: i32,
    change: &BotChange,
) -> Result<Done, StaffError> {
    if *change == BotChange::default() {
        return Err(StaffError::Invalid("input"));
    }
    validate(change)?;
    let before: Value = work
        .transaction
        .query_opt(
            &format!(
                "SELECT {FACTS} FROM bots
                 WHERE user_id = $1 AND state IN ('active', 'paused') FOR NO KEY UPDATE"
            ),
            &[&user_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?
        .get(0);
    if let Some(show) = change.show_badge {
        work.transaction
            .execute(
                "UPDATE users SET username = CASE WHEN $2 THEN username || ' [BOT]'
                                         ELSE left(username, -6) END,
                              show_bot_badge = $2
             WHERE id = $1 AND is_bot AND show_bot_badge <> $2",
                &[&user_id, &show],
            )
            .await
            .map_err(bot_name_error)?;
    }
    // A bot that would have slept looks at its new hours now.
    let after: Value = work
        .transaction
        .query_one(
            &format!(
                "UPDATE bots
                 SET personality = COALESCE($2, personality),
                     difficulty = COALESCE($3, difficulty),
                     active_from_hour = COALESCE($4, active_from_hour),
                     active_hours = COALESCE($5, active_hours),
                     actions_per_hour = COALESCE($6, actions_per_hour),
                     next_turn_at = LEAST(next_turn_at, now() + INTERVAL '1 minute')
                 WHERE user_id = $1 RETURNING {FACTS}"
            ),
            &[
                &user_id,
                &change.personality,
                &change.difficulty,
                &change.active_from_hour,
                &change.active_hours,
                &change.actions_per_hour,
            ],
        )
        .await?
        .get(0);
    Ok(Done::new(before, after))
}

/// Takes effect at the next decision of each bot. All, a universe and one bot
/// are three switches: a bot plays when none of them is off.
pub(super) async fn pause(
    work: &Work<'_>,
    scope: BotScope,
    paused: bool,
) -> Result<Done, StaffError> {
    let was = match scope {
        BotScope::All => {
            let was: Option<bool> = work
                .transaction
                .query_opt(
                    "SELECT current_value <> 'true' FROM config_parameters
                     WHERE parameter_key = 'bots.enabled'",
                    &[],
                )
                .await?
                .map(|row| row.get(0));
            let was =
                was.ok_or_else(|| StaffError::Database("bots.enabled is missing".to_string()))?;
            if was != paused {
                set(work, "bots.enabled", if paused { "false" } else { "true" }).await?;
            }
            was
        }
        BotScope::Universe(id) => {
            let was = work
                .transaction
                .query_opt(
                    "SELECT bots_paused FROM universes WHERE id = $1 FOR NO KEY UPDATE",
                    &[&id],
                )
                .await?
                .ok_or(StaffError::NotFound)?
                .get(0);
            work.transaction
                .execute(
                    "UPDATE universes SET bots_paused = $2 WHERE id = $1",
                    &[&id, &paused],
                )
                .await?;
            was
        }
        BotScope::One(id) => {
            let state: String = work
                .transaction
                .query_opt(
                    "SELECT state FROM bots
                     WHERE user_id = $1 AND state IN ('active', 'paused') FOR NO KEY UPDATE",
                    &[&id],
                )
                .await?
                .ok_or(StaffError::Conflict("state_changed"))?
                .get(0);
            work.transaction
                .execute(
                    "UPDATE bots
                     SET state = CASE WHEN $2::BOOLEAN THEN 'paused' ELSE 'active' END
                     WHERE user_id = $1",
                    &[&id, &paused],
                )
                .await?;
            state == "paused"
        }
    };
    let facts = |paused: bool| json!({"scope": scope.describe(), "paused": paused});
    Ok(Done::new(facts(was), facts(paused)))
}

/// Also takes out paused bots. The fleets come home first; the worker does it.
pub(super) async fn remove(work: &Work<'_>, scope: BotScope) -> Result<Done, StaffError> {
    let (universe, one) = match scope {
        BotScope::All => (None, None),
        BotScope::Universe(id) => (Some(id), None),
        BotScope::One(id) => (None, Some(id)),
    };
    let removing = work
        .transaction
        .execute(
            "UPDATE bots SET state = 'removing', next_turn_at = now()
             FROM users AS account
             WHERE account.id = bots.user_id AND bots.state IN ('active', 'paused')
               AND ($1::BIGINT IS NULL OR account.universe_id = $1)
               AND ($2::INTEGER IS NULL OR bots.user_id = $2)",
            &[&universe, &one],
        )
        .await?;
    if removing == 0 && one.is_some() {
        return Err(StaffError::Conflict("state_changed"));
    }
    Ok(Done::new(
        json!({"scope": scope.describe()}),
        json!({"scope": scope.describe(), "removing": removing}),
    ))
}

#[cfg(test)]
mod username_tests {
    use super::*;

    #[test]
    fn bot_names_cannot_look_like_staff() {
        for stem in ["SuperAdmin", "M0D", "S_t_a_f_f", "A_d_m_1_n"] {
            assert!(!handle(stem), "{stem}");
        }
    }

    #[test]
    fn generated_handles_respect_custom_names_and_make_distinct_batches() {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(31);
        let mut all = std::collections::HashSet::new();
        let custom = vec!["Luna".to_string(), "Odin".to_string()];
        for _ in 0..100 {
            let names = automatic_handles(&mut rng, &custom, 50);
            assert_eq!(names.len(), 50);
            assert_eq!(&names[..2], &custom);
            assert!(names.iter().all(|stem| handle(stem)));
            let unique: std::collections::HashSet<_> =
                names.iter().map(|s| s.to_ascii_lowercase()).collect();
            assert_eq!(unique.len(), 50);
            all.extend(unique);
        }
        assert!(all.len() > 2000, "{}", all.len());
    }

    #[test]
    fn short_bot_handles_never_collide_across_universes_or_batches() {
        let mut names = std::collections::HashSet::new();
        assert!(NAMES.iter().all(|stem| handle(stem)));
        for universe in [1, 2, 26, 27, 28, 500, i64::MAX] {
            for number in (1..=250).chain([i64::MAX]) {
                let name = bot_username("QuietOrbit", universe, number);
                assert!(name.ends_with(BOT_MARK) && name.len() <= 50);
                assert!(names.insert(name.to_ascii_lowercase()));
                assert!(bot_username("SixteenCharacter", universe, number).len() <= 50);
            }
        }
        assert_eq!(bot_username("niko", 1, 1), "niko53 [BOT]");
        assert_eq!(bot_username("niko7", 2, 1), "niko7_53a [BOT]");
        assert_eq!(bot_username("niko7_", 2, 1), "niko7__53a [BOT]");
        let mut custom = std::collections::HashSet::new();
        for stem in ["niko", "niko7", "niko7_", "niko7__", "niko71"] {
            for id in 1..=1000 {
                assert!(custom.insert(bot_username(stem, 1, id)));
            }
        }
    }
}
