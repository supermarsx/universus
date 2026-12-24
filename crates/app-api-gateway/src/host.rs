//! `app-api-gateway player unlock <username> --json`, for the command `universus`
//! on the server itself. It is here because only this service has the key with
//! which failed sign-ins are counted.

use platform_db::{normalize_account_email, AuthAttemptScope, ShardRouter, StaffError};
use serde_json::json;

use crate::accounts::SessionSecurityConfig;

const USAGE: &str = "usage: app-api-gateway player unlock <username> --json

Without arguments the service starts.";

/// What is counted by address, for all shards together in the directory.
const BY_ADDRESS: [AuthAttemptScope; 2] =
    [AuthAttemptScope::Account, AuthAttemptScope::RecoveryAccount];
/// What is counted by account number, on the shard of the account.
const BY_NUMBER: [AuthAttemptScope; 3] = [
    AuthAttemptScope::VerificationAccount,
    AuthAttemptScope::SecondFactor,
    AuthAttemptScope::PasswordConfirmation,
];

async fn unlock(username: &str) -> Result<(), StaffError> {
    let security = SessionSecurityConfig::from_environment().map_err(StaffError::Database)?;
    let router = ShardRouter::from_environment().map_err(StaffError::Database)?;
    let home = router.host_database_of(username).await?;
    let mut address = Vec::new();
    home.host_unlock_player(username, |user_id, email| {
        address = security.digest_account(&normalize_account_email(email));
        let number = security.digest_account_id(&user_id.to_string());
        BY_ADDRESS
            .map(|scope| (scope, address.clone()))
            .into_iter()
            .chain(BY_NUMBER.map(|scope| (scope, number.clone())))
            .collect()
    })
    .await?;
    for scope in BY_ADDRESS {
        router
            .directory()
            .clear_auth_attempts(scope, &address)
            .await
            .map_err(|error| StaffError::Database(format!("{error:?}")))?;
    }
    Ok(())
}

/// The exit code.
pub async fn run(command: &[String]) -> i32 {
    let command: Vec<&str> = command.iter().map(String::as_str).collect();
    let ["player", "unlock", username, "--json"] = command.as_slice() else {
        eprintln!("{USAGE}");
        return 2;
    };
    match unlock(username).await {
        Ok(()) => {
            println!("{}", json!({ "username": username, "unlocked": true }));
            0
        }
        Err(error) => {
            println!("{}", json!({ "error": error.code() }));
            eprintln!("{error}");
            1
        }
    }
}
