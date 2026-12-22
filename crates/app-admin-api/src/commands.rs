//! From a request body to a [`StaffChange`]. Every change names itself with a
//! `commandId` of the page's choice, so that a repeated request acts once.

use axum::response::Response;
use platform_db::{Database, StaffActor, StaffChange, StaffError, StaffRequest};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::response::{ok, staff_error};

/// The parts that every change has.
pub struct Command<T> {
    pub command_id: String,
    pub reason: Option<String>,
    pub body: T,
}

/// Takes `commandId` and `reason` out of the body. What is left must be exactly
/// a `T`.
pub fn read_command<T: DeserializeOwned>(body: Value) -> Result<Command<T>, StaffError> {
    let Value::Object(mut fields) = body else {
        return Err(StaffError::Invalid("input"));
    };
    let command_id = match fields.remove("commandId") {
        Some(Value::String(id)) => id,
        _ => return Err(StaffError::Invalid("command_id")),
    };
    let reason = match fields.remove("reason") {
        None | Some(Value::Null) => None,
        Some(Value::String(reason)) => Some(reason),
        Some(_) => return Err(StaffError::Invalid("reason_required")),
    };
    Ok(Command {
        command_id,
        reason,
        body: serde_json::from_value(Value::Object(fields))
            .map_err(|_| StaffError::Invalid("input"))?,
    })
}

pub async fn change<T: DeserializeOwned>(
    database: &Database,
    actor: &StaffActor,
    body: Value,
    change: impl FnOnce(T) -> Result<StaffChange, StaffError>,
) -> Result<Value, StaffError> {
    let command = read_command::<T>(body)?;
    let request = StaffRequest {
        command_id: command.command_id,
        reason: command.reason,
        change: change(command.body)?,
    };
    database.staff_change(actor, &request).await
}

/// `change`, answered.
pub async fn run<T: DeserializeOwned>(
    database: &Database,
    actor: &StaffActor,
    body: Value,
    make: impl FnOnce(T) -> Result<StaffChange, StaffError>,
) -> Response {
    match change(database, actor, body, make).await {
        Ok(answer) => ok(answer),
        Err(refused) => staff_error(refused),
    }
}

/// A body with nothing but `commandId` and `reason`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}
