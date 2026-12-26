//! Sessions, tokens, passwords, second factors and the rights of staff.

use deadpool_postgres::{Client, Transaction};
use serde_json::{json, Value};

use super::{count, import, text, Restore};
use crate::DbResult;

/// Whatever lets somebody in was perhaps used up or taken back after the chosen
/// moment. Everybody signs in again.
pub(super) async fn close_access(transaction: &Transaction<'_>) -> DbResult<Value> {
    let mut closed = serde_json::Map::new();
    for (what, sql) in [
        (
            "sessions",
            "UPDATE auth_sessions SET revoked_at = now(), revoke_reason = 'restore'
             WHERE revoked_at IS NULL",
        ),
        ("staffSessions", "DELETE FROM staff_sessions"),
        ("staffCodes", "DELETE FROM staff_activation_codes"),
        (
            "staffViews",
            "UPDATE staff_views SET ended_at = now() WHERE ended_at IS NULL",
        ),
        // The way back from a stolen address stays open; carry_over closes it
        // where it was used.
        (
            "links",
            "UPDATE auth_action_tokens SET revoked_at = now()
             WHERE revoked_at IS NULL AND consumed_at IS NULL AND purpose <> 'email_change_undo'",
        ),
        ("signInsInProgress", "DELETE FROM auth_oauth_flows"),
        ("passkeyChallenges", "DELETE FROM auth_passkey_challenges"),
        (
            "assistantTokens",
            "UPDATE mcp_tokens SET revoked_at = now() WHERE revoked_at IS NULL",
        ),
        (
            "phoneCodes",
            "UPDATE communication_phone_verifications SET closed_at = now(), phone_number = NULL
             WHERE closed_at IS NULL",
        ),
        (
            "exportLinks",
            "UPDATE privacy_export_artifacts
             SET download_token_digest = NULL, token_issued_at = NULL, token_expires_at = NULL
             WHERE download_token_digest IS NOT NULL",
        ),
        // No code of an authenticator app from before now counts again.
        (
            "secondFactors",
            "UPDATE auth_second_factors
             SET last_used_step = GREATEST(last_used_step, floor(EXTRACT(EPOCH FROM now()) / 30)::BIGINT)",
        ),
    ] {
        closed.insert(what.into(), count(transaction, what, sql).await?.into());
    }
    Ok(Value::Object(closed))
}

/// What people did for their safety, and what was taken away from somebody,
/// stays so. Nothing here gives anybody more than they had at the chosen moment.
pub(super) async fn carry_over(
    transaction: &Transaction<'_>,
    lost: &Client,
    restore: &Restore<'_>,
    todo: &mut Vec<Value>,
) -> DbResult<Value> {
    let since = restore.restored_to;
    for (table, columns, condition) in [
        (
            "users",
            "id, universe_id, created_at, username, email, password_hash, is_banned, privacy_erased_at, verification_warned_at",
            "TRUE",
        ),
        ("auth_second_factors", "*", "TRUE"),
        ("auth_recovery_codes", "*", "TRUE"),
        ("staff_factor_approvals", "*", "TRUE"),
        ("auth_external_identities", "*", "TRUE"),
        ("staff_role_grants", "*", "TRUE"),
        ("admin_site_address", "*", "TRUE"),
        ("communication_blocks", "*", "TRUE"),
        ("privacy_held_accounts", "*", "TRUE"),
        ("privacy_legal_holds", "*", "released_at IS NULL"),
        (
            "auth_action_tokens",
            "*",
            "purpose = 'email_change_undo' AND consumed_at IS NULL AND revoked_at IS NULL",
        ),
        ("privacy_consents", "*", "status <> 'granted' AND updated_at >= $1"),
        ("privacy_communication_preferences", "*", "NOT enabled AND updated_at >= $1"),
        ("account_suspensions", "id, user_id, reason, suspended_at, expires_at, is_active", "is_active"),
        (
            "gdpr_requests",
            "id, user_id, universe_id, request_type, status, created_at, cancelled_at, cancellation_reason_code",
            "(created_at >= $1 OR cancelled_at >= $1)",
        ),
    ] {
        let columns: Vec<&str> = columns.split(", ").collect();
        import(transaction, lost, table, &columns, condition, since).await?;
    }
    // The same number is the same person only if the account is as old.
    transaction
        .batch_execute(
            "CREATE TEMP TABLE same_accounts ON COMMIT DROP AS
             SELECT here.id FROM users AS here
             JOIN lost_users AS there ON there.id = here.id
                  AND there.created_at IS NOT DISTINCT FROM here.created_at;
             CREATE TEMP TABLE same_people ON COMMIT DROP AS
             SELECT here.id FROM users AS here
             JOIN lost_users AS there ON there.id = here.id
                  AND there.created_at IS NOT DISTINCT FROM here.created_at
             WHERE there.privacy_erased_at IS NULL AND here.privacy_erased_at IS NULL;
             CREATE TEMP TABLE other_factors ON COMMIT DROP AS
             SELECT id FROM same_people
             WHERE (SELECT (secret_ciphertext, confirmed_at) FROM auth_second_factors WHERE user_id = id)
                   IS DISTINCT FROM
                   (SELECT (secret_ciphertext, confirmed_at) FROM lost_auth_second_factors WHERE user_id = id)",
        )
        .await
        .map_err(text)?;

    let mut carried = serde_json::Map::new();
    for (what, sql) in [
        (
            "passwords",
            "UPDATE users SET password_hash = there.password_hash
             FROM lost_users AS there JOIN same_people USING (id)
             WHERE users.id = there.id AND users.password_hash <> there.password_hash",
        ),
        // Without it the next deletion of old records takes what a court may want.
        // A hold on a request that is gone becomes one on the account.
        (
            "legalHolds",
            "INSERT INTO privacy_legal_holds (universe_id, user_id, reason, review_on, placed_by)
             SELECT users.universe_id, users.id,
                    COALESCE(there.reason, 'It was on a request that a restore of the database lost.'),
                    COALESCE(there.review_on, CURRENT_DATE + 90),
                    (SELECT id FROM same_people WHERE id = there.placed_by)
             FROM lost_privacy_held_accounts AS held
             JOIN same_people ON same_people.id = held.user_id
             JOIN users ON users.id = held.user_id
             LEFT JOIN lost_privacy_legal_holds AS there ON there.user_id = held.user_id
             WHERE held.user_id NOT IN (SELECT user_id FROM privacy_held_accounts)",
        ),
        (
            "warningsAlreadySent",
            "UPDATE users SET verification_warned_at = there.verification_warned_at
             FROM lost_users AS there JOIN same_people USING (id)
             WHERE users.id = there.id AND users.verification_warned_at IS NULL
               AND there.verification_warned_at IS NOT NULL",
        ),
        // Turned on, off or replaced since.
        (
            "secondFactorsRemoved",
            "DELETE FROM auth_second_factors WHERE user_id IN (SELECT id FROM other_factors)",
        ),
        (
            "secondFactors",
            "INSERT INTO auth_second_factors SELECT * FROM lost_auth_second_factors
             WHERE user_id IN (SELECT id FROM other_factors)",
        ),
        (
            "approvalsRemoved",
            "DELETE FROM staff_factor_approvals AS here
             WHERE NOT EXISTS (SELECT 1 FROM lost_staff_factor_approvals AS there
                               WHERE there.user_id = here.user_id
                                 AND there.factor_confirmed_at = here.factor_confirmed_at)",
        ),
        (
            "recoveryCodesRemoved",
            "DELETE FROM auth_recovery_codes AS here
             WHERE NOT EXISTS (SELECT 1 FROM lost_auth_recovery_codes AS there
                               WHERE there.user_id = here.user_id
                                 AND there.code_digest = here.code_digest
                                 AND there.used_at IS NULL)",
        ),
        (
            "recoveryCodes",
            "INSERT INTO auth_recovery_codes
             SELECT there.* FROM lost_auth_recovery_codes AS there
             JOIN auth_second_factors AS factor USING (user_id)
             WHERE there.user_id IN (SELECT id FROM same_people) AND there.used_at IS NULL
             ON CONFLICT DO NOTHING",
        ),
        (
            "signInsWithOthersRemoved",
            "DELETE FROM auth_external_identities AS here
             WHERE NOT EXISTS (SELECT 1 FROM lost_auth_external_identities AS there
                               WHERE there.user_id = here.user_id AND there.issuer = here.issuer
                                 AND there.subject = here.subject)",
        ),
        (
            "undoLinksUsed",
            "UPDATE auth_action_tokens AS here SET revoked_at = now()
             WHERE purpose = 'email_change_undo' AND revoked_at IS NULL AND consumed_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM lost_auth_action_tokens AS there
                               WHERE there.token_digest = here.token_digest)",
        ),
        (
            "adminAddress",
            "UPDATE admin_site_address AS here SET slug = there.slug, created_at = there.created_at
             FROM lost_admin_site_address AS there WHERE here.slug <> there.slug",
        ),
        (
            "blockedAddresses",
            "INSERT INTO communication_blocks SELECT * FROM lost_communication_blocks
             ON CONFLICT DO NOTHING",
        ),
        (
            "consentsWithdrawn",
            "UPDATE privacy_consents AS here SET status = there.status
             FROM lost_privacy_consents AS there
             WHERE here.universe_id = there.universe_id AND here.user_id = there.user_id
               AND here.purpose = there.purpose AND here.channel = there.channel
               AND here.status = 'granted' AND here.user_id IN (SELECT id FROM same_people)",
        ),
        (
            "mailTurnedOff",
            "UPDATE privacy_communication_preferences AS here SET enabled = FALSE
             FROM lost_privacy_communication_preferences AS there
             WHERE here.universe_id = there.universe_id AND here.user_id = there.user_id
               AND here.channel = there.channel AND here.category = there.category
               AND here.enabled AND here.user_id IN (SELECT id FROM same_people)",
        ),
        // Whoever took an erasure back must not lose the account to it. Work that
        // has begun is given back first: only then can a request be withdrawn.
        (
            "requestsGivenBack",
            "UPDATE gdpr_requests AS here SET status = 'queued'
             FROM lost_gdpr_requests AS there
             WHERE here.id = there.id AND here.user_id = there.user_id
               AND here.universe_id = there.universe_id AND here.request_type = there.request_type
               AND there.status = 'cancelled' AND here.status = 'processing'
               AND NOT here.legal_hold_active AND here.user_id IN (SELECT id FROM same_people)",
        ),
        (
            "requestsWithdrawn",
            "UPDATE gdpr_requests AS here
             SET status = 'cancelled', cancelled_at = there.cancelled_at,
                 cancelled_by_user_id = here.user_id,
                 cancellation_reason_code = there.cancellation_reason_code
             FROM lost_gdpr_requests AS there
             WHERE here.id = there.id AND here.user_id = there.user_id
               AND here.universe_id = there.universe_id AND here.request_type = there.request_type
               AND there.status = 'cancelled'
               AND here.status IN ('pending', 'cooling_off', 'in_review', 'approved', 'queued', 'failed')
               AND NOT here.legal_hold_active AND here.user_id IN (SELECT id FROM same_people)",
        ),
        (
            "privacyWorkStopped",
            "UPDATE privacy_outbox AS job
             SET status = 'cancelled', lease_owner = NULL, lease_expires_at = NULL,
                 last_error_code = 'restore', updated_at = now()
             FROM gdpr_requests AS request
             WHERE request.id = job.request_id AND request.status = 'cancelled'
               AND job.status IN ('pending', 'retry', 'processing')",
        ),
    ] {
        carried.insert(what.into(), count(transaction, what, sql).await?.into());
    }

    // Rights that were taken away. The database insists on one superadmin, so
    // if all of them changed a person has to look.
    transaction
        .batch_execute("SAVEPOINT rights")
        .await
        .map_err(text)?;
    match count(
        transaction,
        "staffRightsRemoved",
        "DELETE FROM staff_role_grants AS here
         WHERE NOT EXISTS (SELECT 1 FROM lost_staff_role_grants AS there
                           WHERE there.user_id = here.user_id AND there.role_id = here.role_id
                             AND there.universe_id IS NOT DISTINCT FROM here.universe_id)",
    )
    .await
    {
        Ok(removed) => {
            carried.insert("staffRightsRemoved".into(), removed.into());
        }
        Err(error) => {
            transaction
                .batch_execute("ROLLBACK TO SAVEPOINT rights")
                .await
                .map_err(text)?;
            todo.push(
                json!({ "what": "staff_rights", "blocks": true, "text": format!(
                "Rights that were taken away since are back: {error}. Name a superadmin first \
                 (service staff superadmin <name>), then repeat this command.") }),
            );
        }
    }

    for (what, text_for_operator, sql) in [
        (
            "accounts_lost",
            "They signed up after the chosen moment and have to sign up again.",
            "SELECT id AS user_id, username::TEXT AS detail FROM lost_users AS there
             WHERE privacy_erased_at IS NULL
               AND universe_id IN (SELECT id FROM universes)
               AND NOT EXISTS (SELECT 1 FROM users WHERE users.id = there.id
                               AND users.created_at IS NOT DISTINCT FROM there.created_at)
             ORDER BY id",
        ),
        (
            "universe_not_here_yet",
            "Their universe came to this shard after the chosen moment. If it was new, it is gone. \
             If it was moved, they are at the shard it came from, as at the chosen moment, but \
             nothing they did after the move was carried over: better restore to a moment after \
             the move, or compare payments, passwords and erasures of that time by hand.",
            "SELECT id AS user_id, 'universe ' || universe_id AS detail FROM lost_users AS there
             WHERE privacy_erased_at IS NULL AND universe_id > 0
               AND universe_id NOT IN (SELECT id FROM universes)
             ORDER BY id",
        ),
        (
            "addresses_changed",
            "Their address is the earlier one again. If mail there is no longer theirs, correct it.",
            "SELECT here.id AS user_id, NULL::TEXT AS detail FROM users AS here
             JOIN lost_users AS there USING (id) JOIN same_people USING (id)
             WHERE LOWER(here.email) <> LOWER(there.email) ORDER BY id",
        ),
        (
            "bans_to_repeat",
            "They were banned after the chosen moment. Ban them again on the admin site.",
            "SELECT there.user_id, there.reason::TEXT AS detail
             FROM lost_account_suspensions AS there JOIN same_people ON same_people.id = there.user_id
             WHERE (there.expires_at IS NULL OR there.expires_at > now())
               AND NOT EXISTS (SELECT 1 FROM account_suspensions AS here
                               WHERE here.user_id = there.user_id AND here.is_active)
             ORDER BY there.user_id",
        ),
        (
            "privacy_requests_lost",
            "They asked for this after the chosen moment. Tell them, or have them ask again.",
            "SELECT there.user_id, there.request_type || ' (' || there.status || ')' AS detail
             FROM lost_gdpr_requests AS there JOIN same_people ON same_people.id = there.user_id
             WHERE NOT EXISTS (SELECT 1 FROM gdpr_requests AS here
                               WHERE here.id = there.id AND here.user_id = there.user_id)
             ORDER BY there.id",
        ),
        // Under a legal hold a request cannot be withdrawn, here neither.
        (
            "erasures_to_confirm",
            "They withdrew this request, but here it is under a legal hold and open again. \
             Do not approve it.",
            "SELECT here.user_id, 'request ' || here.id AS detail
             FROM gdpr_requests AS here
             JOIN lost_gdpr_requests AS there
                  ON there.id = here.id AND there.user_id = here.user_id
             WHERE here.request_type = 'erasure' AND there.status = 'cancelled'
               AND here.status NOT IN ('completed', 'cancelled', 'rejected')
               AND here.user_id IN (SELECT id FROM same_people)
             ORDER BY here.id",
        ),
    ] {
        list_accounts(transaction, restore, todo, what, text_for_operator, sql).await?;
    }
    Ok(Value::Object(carried))
}

/// Without the lost database nothing tells whether somebody has withdrawn a
/// request that is open here. Only they can say, so what staff have approved
/// already waits long enough to ask them, and to withdraw it once more.
pub(super) async fn hold_open_erasures(
    transaction: &Transaction<'_>,
    restore: &Restore<'_>,
    todo: &mut Vec<Value>,
) -> DbResult<()> {
    count(
        transaction,
        "erasures_to_confirm",
        "UPDATE privacy_outbox AS job
         SET available_at = GREATEST(job.available_at, now() + INTERVAL '7 days'),
             status = CASE job.status WHEN 'processing' THEN 'retry' ELSE job.status END,
             lease_owner = NULL, lease_expires_at = NULL, updated_at = now()
         FROM gdpr_requests AS request
         WHERE request.id = job.request_id AND request.request_type = 'erasure'
           AND job.status IN ('pending', 'retry', 'processing')",
    )
    .await?;
    list_accounts(
        transaction,
        restore,
        todo,
        "erasures_to_confirm",
        "Their request to be erased is open, but they may have withdrawn it after the chosen \
         moment. Ask them before anybody approves it. Those that staff have approved already are \
         carried out in 7 days; until then the player can withdraw the request.",
        "SELECT user_id, 'request ' || id || ' (' || status || ')' AS detail FROM gdpr_requests
         WHERE request_type = 'erasure' AND status NOT IN ('completed', 'cancelled', 'rejected')
         ORDER BY id",
    )
    .await
}

/// Adds the accounts that a query finds (`user_id`, `detail`) to the list of the
/// operator.
async fn list_accounts(
    transaction: &Transaction<'_>,
    restore: &Restore<'_>,
    todo: &mut Vec<Value>,
    what: &str,
    text_for_operator: &str,
    sql: &str,
) -> DbResult<()> {
    let rows = transaction
        .query(sql, &[])
        .await
        .map_err(|error| format!("{what}: {}", text(error)))?;
    // Whoever is erased again in a moment needs nothing else. The lost database
    // may not know of it, if it ends before that.
    let accounts: Vec<Value> = rows
        .iter()
        .filter(|row| {
            let user_id: i32 = row.get("user_id");
            !restore.erased.iter().any(|gone| gone.user_id == user_id)
        })
        .map(|row| {
            json!({
                "userId": row.get::<_, i32>("user_id"),
                "detail": row.get::<_, Option<String>>("detail"),
            })
        })
        .collect();
    if !accounts.is_empty() {
        todo.push(json!({
            "what": what, "text": text_for_operator, "count": accounts.len(), "accounts": accounts,
        }));
    }
    Ok(())
}
