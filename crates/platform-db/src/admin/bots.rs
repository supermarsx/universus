//! Computer players, made and kept by staff (BOT-003, BOT-010).

use adapter_provider_bot::Personality;
use deadpool_postgres::Object;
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

const NAMES: [&str; 24] = [
    "Altair",
    "Antares",
    "Bellatrix",
    "Canopus",
    "Capella",
    "Castor",
    "Deneb",
    "Electra",
    "Elnath",
    "Hadar",
    "Izar",
    "Kochab",
    "Lyra",
    "Merak",
    "Mira",
    "Naos",
    "Phecda",
    "Polaris",
    "Regulus",
    "Rigel",
    "Sadr",
    "Sirius",
    "Spica",
    "Vega",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotScope {
    All,
    Universe(i64),
    One(i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBots {
    /// `None` spreads them over all personalities.
    pub personality: Option<String>,
    pub difficulty: i16,
    /// Hour of the day in UTC.
    pub active_from_hour: i16,
    pub active_hours: i16,
    pub actions_per_hour: i16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotChange {
    pub personality: Option<String>,
    pub difficulty: Option<i16>,
    pub active_from_hour: Option<i16>,
    pub active_hours: Option<i16>,
    pub actions_per_hour: Option<i16>,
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
    validate(&BotChange {
        personality: settings.personality.clone(),
        difficulty: Some(settings.difficulty),
        active_from_hour: Some(settings.active_from_hour),
        active_hours: Some(settings.active_hours),
        actions_per_hour: Some(settings.actions_per_hour),
    })?;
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
        let star = NAMES[rand::thread_rng().gen_range(0..NAMES.len())];
        // The number is unique here, the universe is unique among all shards.
        let name: String = work
            .transaction
            .query_one(
                "UPDATE users
                 SET username = $2 || '-' || $3::BIGINT || '-' || nextval('bot_number_seq') || $4,
                     is_bot = TRUE, email_verified = TRUE
                 WHERE id = $1 RETURNING username",
                &[&user_id, &star, &universe_id, &BOT_MARK],
            )
            .await?
            .get(0);
        let personality = match &settings.personality {
            Some(name) => name.as_str(),
            None => Personality::ALL[index % Personality::ALL.len()].as_str(),
        };
        // The first turns are spread over the time of one, so that a thousand
        // new bots do not all begin in the same second.
        work.transaction
            .execute(
                "INSERT INTO bots
                    (user_id, personality, difficulty, seed, active_from_hour, active_hours,
                     actions_per_hour, created_by, next_turn_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                         now() + random() * INTERVAL '1 hour' / $7::SMALLINT)",
                &[
                    &user_id,
                    &personality,
                    &settings.difficulty,
                    &rand::random::<i64>(),
                    &settings.active_from_hour,
                    &settings.active_hours,
                    &settings.actions_per_hour,
                    &work.staff_id,
                ],
            )
            .await?;
        created.push(json!({"id": user_id, "username": name, "personality": personality}));
    }
    Ok(Done::new(
        Value::Null,
        json!({"universeId": universe_id, "bots": created}),
    ))
}

const FACTS: &str = "jsonb_build_object(
    'personality', personality, 'difficulty', difficulty, 'activeFromHour', active_from_hour,
    'activeHours', active_hours, 'actionsPerHour', actions_per_hour)";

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
