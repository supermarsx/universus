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

// The admin generator embeds this same catalogue. Stems contain no numeric
// tag: bot_username adds it once, after the database reserves the sequence.
#[derive(serde::Deserialize)]
struct HandlePool<'a> {
    #[serde(borrow)]
    handles: Vec<&'a str>,
    nicknames: Vec<&'a str>,
    prefixes: Vec<&'a str>,
    tails: Vec<&'a str>,
    jokes: Vec<&'a str>,
}

static HANDLES: std::sync::LazyLock<HandlePool<'static>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("bot_handles.json")).expect("invalid bot handle pool")
});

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
    pub exact_usernames: bool,
    pub planet_names: Vec<String>,
    /// Offset between consecutive start times, modulo 24.
    pub stagger_hours: i16,
    /// `None` spreads them over all personalities.
    pub personality: Option<String>,
    pub difficulty: i16,
    /// Hour of the day in UTC.
    pub active_from_hour: i16,
    pub active_hours: i16,
    pub actions_per_hour: i16,
    pub capabilities: Option<Value>,
    pub show_badge: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotChange {
    pub username: Option<String>,
    pub planet_names: Vec<(i32, String)>,
    pub personality: Option<String>,
    pub difficulty: Option<i16>,
    pub active_from_hour: Option<i16>,
    pub active_hours: Option<i16>,
    pub actions_per_hour: Option<i16>,
    pub capabilities: Option<Value>,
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
    if let Some(value) = &change.capabilities {
        let keys = value
            .as_object()
            .ok_or(StaffError::Invalid("capabilities"))?;
        let defaults = json!(adapter_provider_bot::Capabilities::default());
        if keys.is_empty()
            || keys.iter().any(|(key, value)| {
                if key == "daily_shop_budget" {
                    !value
                        .as_i64()
                        .is_some_and(|budget| (0..=1_000_000).contains(&budget))
                } else {
                    !defaults[key].is_boolean() || !value.is_boolean()
                }
            })
        {
            return Err(StaffError::Invalid("capabilities"));
        }
    }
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

// Favor short, lowercase callsigns. Occasionally use a nickname or a joke
// as written rather than bolting a random surname onto a complete handle.
fn suggested_handle<R: Rng + ?Sized>(rng: &mut R) -> String {
    let pick = rng.gen_range(0..100);
    match pick {
        0..=9 => HANDLES.jokes.choose(rng).unwrap().to_string(),
        10..=21 => HANDLES.nicknames.choose(rng).unwrap().to_string(),
        22..=44 => HANDLES.handles.choose(rng).unwrap().to_string(),
        _ => {
            let prefix = HANDLES.prefixes.choose(rng).unwrap();
            let tail = HANDLES.tails.choose(rng).unwrap();
            if prefix == tail {
                return tail.to_string();
            }
            match pick {
                45..=51 => format!("{prefix}_{tail}"),
                52..=61 => format!("{prefix}{}{}", tail[..1].to_uppercase(), &tail[1..]),
                _ => format!("{prefix}{tail}"),
            }
        }
    }
}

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
        let name = suggested_handle(rng);
        if handle(&name) && taken.insert(name.to_ascii_lowercase()) {
            result.push(name);
        }
    }
    for &name in &HANDLES.handles {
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

// Exact names follow the player registration alphabet. The badge is always
// supplied by the server, never by the operator's input.
fn player_name(name: &str) -> bool {
    (3..=32).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        && !crate::reserved_player_name(name)
}

fn planet_name(name: &str) -> Result<&str, StaffError> {
    let name = name.trim();
    if name.chars().count() > 32
        || name.chars().any(char::is_control)
        || game_messaging::check_player_text(name).is_err()
    {
        return Err(StaffError::Invalid("planet_names"));
    }
    Ok(name)
}

/// Reserve both forms so a hidden badge cannot disguise a duplicate. The
/// unique index remains authoritative if another player signs up concurrently.
async fn choose_name(
    work: &Work<'_>,
    user_id: i32,
    universe_id: i64,
    stem: &str,
    exact: bool,
    show: bool,
) -> Result<String, StaffError> {
    for _ in 0..16 {
        let bare = if exact {
            stem.to_owned()
        } else {
            let number: i64 = work
                .transaction
                .query_one("SELECT nextval('bot_number_seq')", &[])
                .await?
                .get(0);
            let mut generated = bot_username(stem, universe_id, number);
            generated.truncate(generated.len() - BOT_MARK.len());
            if crate::reserved_player_name(&generated) {
                continue;
            }
            generated
        };
        let marked = format!("{bare}{BOT_MARK}");
        let reserved: bool = work.transaction.query_one(
            "SELECT pg_try_advisory_xact_lock(hashtextextended('bot-name:' || lower($1::text), 0))",
            &[&bare],
        ).await?.get(0);
        if !reserved {
            if exact {
                return Err(StaffError::Busy("bot name is being changed".into()));
            }
            continue;
        }
        if work.transaction.query_opt(
            "SELECT 1 FROM users WHERE id <> $1 AND lower(btrim(username)) IN (lower($2),lower($3)) LIMIT 1",
            &[&user_id,&bare,&marked],
        ).await?.is_none() {
            return Ok(if show { marked } else { bare });
        }
        if exact {
            break;
        }
    }
    Err(StaffError::Conflict("username_taken"))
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
    if settings.usernames.len() > count as usize {
        return Err(StaffError::Invalid("usernames"));
    }
    if settings.planet_names.len() > count as usize {
        return Err(StaffError::Invalid("planet_names"));
    }
    let homes = settings
        .planet_names
        .iter()
        .map(|name| planet_name(name))
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen = std::collections::HashSet::new();
    let mut custom = Vec::new();
    for name in &settings.usernames {
        let name = if settings.exact_usernames {
            name.trim()
        } else {
            name.as_str()
        };
        if settings.exact_usernames && name.is_empty() {
            continue;
        }
        let valid = if settings.exact_usernames {
            player_name(name)
        } else {
            handle(name)
        };
        if !valid || !seen.insert(name.to_ascii_lowercase()) {
            return Err(StaffError::Invalid("usernames"));
        }
        custom.push(name.to_owned());
    }
    validate(&BotChange {
        personality: settings.personality.clone(),
        difficulty: Some(settings.difficulty),
        active_from_hour: Some(settings.active_from_hour),
        active_hours: Some(settings.active_hours),
        actions_per_hour: Some(settings.actions_per_hour),
        capabilities: settings.capabilities.clone(),
        show_badge: Some(settings.show_badge),
        ..BotChange::default()
    })?;
    let handles = automatic_handles(&mut rand::thread_rng(), &custom, count as usize);
    let mut generated = handles.iter().skip(custom.len()).map(String::as_str);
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
        let supplied = settings
            .usernames
            .get(offset)
            .map(|name| name.trim())
            .filter(|name| !name.is_empty());
        let stem = supplied
            .or_else(|| generated.next())
            .ok_or(StaffError::Invalid("usernames"))?;
        let name = choose_name(
            work,
            user_id,
            universe_id,
            stem,
            settings.exact_usernames && supplied.is_some(),
            settings.show_badge,
        )
        .await?;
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
                     actions_per_hour, created_by, capabilities, next_turn_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, COALESCE($9::jsonb, '{}'),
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
                    &settings.capabilities,
                ],
            )
            .await?;
        // Registration already gave every new account a random home.
        let home = homes.get(offset).copied().unwrap_or_default();
        let home = if home.is_empty() {
            work.transaction
                .query_one(
                    "SELECT name FROM planets WHERE user_id=$1 AND universe_id=$2",
                    &[&user_id, &universe_id],
                )
                .await?
        } else {
            work.transaction
                .query_one(
                    "UPDATE planets SET name=$3 WHERE user_id=$1 AND universe_id=$2 RETURNING name",
                    &[&user_id, &universe_id, &home],
                )
                .await?
        }
        .get::<_, String>(0);
        created.push(json!({"id": user_id, "username": name, "planetName":home, "personality": personality, "activeFromHour": start}));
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
    'activeHours', active_hours, 'actionsPerHour', actions_per_hour, 'capabilities', capabilities,
    'username', (SELECT username FROM users WHERE id = bots.user_id),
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
    let mut before: Value = work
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
    let account = work
        .transaction
        .query_opt(
            "SELECT universe_id,username,show_bot_badge FROM users
         WHERE id=$1 AND is_bot AND privacy_erased_at IS NULL FOR NO KEY UPDATE",
            &[&user_id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let universe_id: i64 = account.get("universe_id");
    let old_name: &str = account.get("username");
    let shown: bool = account.get("show_bot_badge");
    let show = change.show_badge.unwrap_or(shown);
    if change.username.is_some() || shown != show {
        let (stem, exact) = match change.username.as_deref().map(str::trim) {
            None => (
                old_name
                    .strip_suffix(BOT_MARK)
                    .unwrap_or(old_name)
                    .to_owned(),
                true,
            ),
            Some("") => (
                automatic_handles(&mut rand::thread_rng(), &[], 1)
                    .pop()
                    .ok_or(StaffError::Invalid("username"))?,
                false,
            ),
            Some(name) if player_name(name) => (name.to_owned(), true),
            Some(_) => return Err(StaffError::Invalid("username")),
        };
        let name = choose_name(work, user_id, universe_id, &stem, exact, show).await?;
        work.transaction
            .execute(
                "UPDATE users SET username=$2, show_bot_badge=$3 WHERE id=$1 AND is_bot",
                &[&user_id, &name, &show],
            )
            .await
            .map_err(bot_name_error)?;
    }
    let mut renamed = Vec::new();
    if !change.planet_names.is_empty() {
        let planets = work.transaction.query(
            "SELECT id,name FROM planets WHERE user_id=$1 AND universe_id=$2 ORDER BY id FOR NO KEY UPDATE",
            &[&user_id,&universe_id],
        ).await?;
        let mut owned: Vec<String> = planets.iter().map(|row| row.get("name")).collect();
        let mut seen = std::collections::HashSet::new();
        let mut original = Vec::new();
        for (id, name) in &change.planet_names {
            if !seen.insert(*id) {
                return Err(StaffError::Invalid("planet_names"));
            }
            let row = planets
                .iter()
                .find(|row| row.get::<_, i32>("id") == *id)
                .ok_or(StaffError::NotFound)?;
            original.push(json!({"id":id, "name":row.get::<_,String>("name")}));
            let name = planet_name(name)?;
            if !name.is_empty() {
                owned.push(name.to_owned());
            }
        }
        for (id, input) in &change.planet_names {
            let name = if input.trim().is_empty() {
                let name = crate::gameplay::planet_names::default_planet_name(&owned);
                owned.push(name.clone());
                name
            } else {
                input.trim().to_owned()
            };
            if work
                .transaction
                .execute(
                    "UPDATE planets SET name=$4 WHERE id=$1 AND user_id=$2 AND universe_id=$3",
                    &[id, &user_id, &universe_id, &name],
                )
                .await?
                != 1
            {
                return Err(StaffError::NotFound);
            }
            renamed.push(json!({"id":id,"name":name}));
        }
        before["planetNames"] = json!(original);
    }
    // A bot that would have slept looks at its new hours now.
    let mut after: Value = work
        .transaction
        .query_one(
            &format!(
                "UPDATE bots
                 SET personality = COALESCE($2, personality),
                     difficulty = COALESCE($3, difficulty),
                     active_from_hour = COALESCE($4, active_from_hour),
                     active_hours = COALESCE($5, active_hours),
                     actions_per_hour = COALESCE($6, actions_per_hour),
                     capabilities = capabilities || COALESCE($7::jsonb, '{{}}'),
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
                &change.capabilities,
            ],
        )
        .await?
        .get(0);
    if !renamed.is_empty() {
        after["planetNames"] = json!(renamed);
    }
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
        assert!(all.len() > 2500, "{}", all.len());
        assert!(HANDLES.handles.contains(&"wormhole") && HANDLES.handles.contains(&"injector"));
        assert_eq!(bot_username("wormhole", 1, 81), "wormhole13 [BOT]");
        assert_eq!(bot_username("injector", 1, 444), "injector444 [BOT]");
        assert!(
            HANDLES
                .jokes
                .iter()
                .filter(|name| all.contains(&name.to_ascii_lowercase()))
                .count()
                > 50
        );
    }

    #[test]
    fn short_bot_handles_never_collide_across_universes_or_batches() {
        let mut names = std::collections::HashSet::new();
        assert!(HANDLES
            .handles
            .iter()
            .chain(&HANDLES.nicknames)
            .chain(&HANDLES.jokes)
            .all(|stem| handle(stem)));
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
