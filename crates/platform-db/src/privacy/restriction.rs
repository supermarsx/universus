//! Processing restriction and the sign-in guard.

use tokio_postgres::Transaction;

use super::jobs::{
    lock_request_and_job, mark_job_delivered, revoke_sessions, set_actor, validate_job_lease,
    validate_request_for_job,
};
use super::types::{
    database_error, validate_reason_code, PrivacyAuthGuard, PrivacyError,
    PrivacyRestrictionEventRow, PrivacyRestrictionReleaseActor, PrivacyRestrictionState,
};
use super::PrivacyStaff;
use crate::rbac::staff_account_error;
use crate::Database;

impl Database {
    pub async fn complete_privacy_restriction_job(
        &self,
        job_id: i64,
        worker_id: &str,
    ) -> Result<bool, PrivacyError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "worker", None, "restriction_applied").await?;
        let Some((request, job)) = lock_request_and_job(&transaction, job_id).await? else {
            return Err(PrivacyError::NotFound);
        };
        if job.status == "delivered" {
            return Ok(false);
        }
        validate_job_lease(&job, worker_id, "privacy.restriction.apply")?;
        validate_request_for_job(&request, "privacy.restriction.apply")?;
        transaction
            .execute(
                "UPDATE users
                 SET privacy_restriction_active = TRUE,
                     privacy_restricted_at = COALESCE(privacy_restricted_at, now()),
                     auth_epoch = auth_epoch + 1
                 WHERE universe_id = $1 AND id = $2",
                &[&job.universe_id, &job.user_id],
            )
            .await
            .map_err(staff_account_error)?;
        revoke_sessions(&transaction, job.user_id).await?;
        insert_restriction_event(
            &transaction,
            job.universe_id,
            job.user_id,
            Some(job.request_id),
            "applied",
            "worker",
            None,
            "restriction_applied",
        )
        .await?;
        let completed = transaction
            .execute(
                "UPDATE gdpr_requests SET status = 'completed'
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3
                   AND status = 'processing' AND legal_hold_active = FALSE",
                &[&job.request_id, &job.universe_id, &job.user_id],
            )
            .await
            .map_err(database_error)?;
        if completed != 1 {
            return Err(PrivacyError::Conflict(
                "privacy request is no longer executable",
            ));
        }
        mark_job_delivered(&transaction, job_id, worker_id).await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(true)
    }

    /// The restriction of one account and who changed it.
    pub async fn privacy_restriction_state(
        &self,
        universe_id: i64,
        user_id: i32,
    ) -> Result<PrivacyRestrictionState, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let account = client
            .query_opt(
                "SELECT privacy_restriction_active,
                    EXTRACT(EPOCH FROM privacy_restricted_at)::BIGINT AS restricted_at_unix,
                    privacy_erasure_pending OR privacy_erased_at IS NOT NULL AS erasing
                 FROM users WHERE universe_id = $1 AND id = $2",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        let events = client
            .query(
                "SELECT id, request_id, action, actor_type, actor_user_id, reason_code,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix
                 FROM privacy_restriction_events
                 WHERE universe_id = $1 AND user_id = $2
                 ORDER BY created_at DESC, id DESC LIMIT 50",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?;
        let active: bool = account.get("privacy_restriction_active");
        Ok(PrivacyRestrictionState {
            active,
            restricted_at_unix: account.get("restricted_at_unix"),
            release_allowed: active && !account.get::<_, bool>("erasing"),
            events: events
                .iter()
                .map(|row| PrivacyRestrictionEventRow {
                    id: row.get("id"),
                    request_id: row.get("request_id"),
                    action: row.get("action"),
                    actor_type: row.get("actor_type"),
                    actor_user_id: row.get("actor_user_id"),
                    reason_code: row.get("reason_code"),
                    created_at_unix: row.get("created_at_unix"),
                })
                .collect(),
        })
    }

    /// Lifts a restriction and records who did it. The `auth_users_security_epoch`
    /// trigger ends every session of the account with it, so the player signs in
    /// again.
    pub async fn release_privacy_restriction(
        &self,
        universe_id: i64,
        user_id: i32,
        actor: PrivacyRestrictionReleaseActor,
        reason_code: &str,
    ) -> Result<PrivacyRestrictionState, PrivacyError> {
        let admin = match actor {
            PrivacyRestrictionReleaseActor::Subject => None,
            PrivacyRestrictionReleaseActor::Admin { user_id } => Some(user_id.into()),
        };
        self.release_privacy_restriction_by(universe_id, user_id, admin, reason_code)
            .await
    }

    /// The same. Without `admin` the player does it.
    pub async fn release_privacy_restriction_by(
        &self,
        universe_id: i64,
        user_id: i32,
        admin: Option<PrivacyStaff>,
        reason_code: &str,
    ) -> Result<PrivacyRestrictionState, PrivacyError> {
        validate_reason_code(reason_code)?;
        let (actor_type, actor_user_id) = match &admin {
            None => ("user", user_id),
            Some(admin) => ("admin", admin.user_id()),
        };
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let _held = match &admin {
            Some(admin) => admin.enter(&*transaction).await?,
            None => None,
        };
        if actor_type == "admin" {
            let allowed: bool = transaction
                .query_one(
                    "SELECT $2::INTEGER <> $3::INTEGER AND EXISTS (
                        SELECT 1 FROM users
                        WHERE id = $2 AND staff_can(id, $1, 'privacy:manage')
                     )",
                    &[&universe_id, &actor_user_id, &user_id],
                )
                .await
                .map_err(database_error)?
                .get(0);
            if !allowed {
                return Err(PrivacyError::Forbidden);
            }
        }
        let account = transaction
            .query_opt(
                "SELECT privacy_restriction_active,
                    privacy_erasure_pending OR privacy_erased_at IS NOT NULL AS erasing
                 FROM users WHERE universe_id = $1 AND id = $2
                 FOR NO KEY UPDATE",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        if !account.get::<_, bool>("privacy_restriction_active") {
            return Err(PrivacyError::Conflict("no restriction is active"));
        }
        if account.get::<_, bool>("erasing") {
            return Err(PrivacyError::Conflict(
                "the account is being erased or already erased",
            ));
        }
        transaction
            .execute(
                "UPDATE users
                 SET privacy_restriction_active = FALSE, privacy_restricted_at = NULL
                 WHERE universe_id = $1 AND id = $2",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?;
        let request_id: Option<i32> = transaction
            .query_one(
                "SELECT (SELECT id FROM gdpr_requests
                         WHERE universe_id = $1 AND user_id = $2
                           AND request_type = 'restriction' AND status = 'completed'
                         ORDER BY requested_at DESC, id DESC LIMIT 1)",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .get(0);
        insert_restriction_event(
            &transaction,
            universe_id,
            user_id,
            request_id,
            "released",
            actor_type,
            Some(actor_user_id),
            reason_code.trim(),
        )
        .await?;
        transaction.commit().await.map_err(database_error)?;
        drop(client);
        self.privacy_restriction_state(universe_id, user_id).await
    }

    pub async fn privacy_auth_guard(
        &self,
        universe_id: i64,
        user_id: i32,
        presented_auth_epoch: i64,
    ) -> Result<PrivacyAuthGuard, PrivacyError> {
        if presented_auth_epoch < 0 {
            return Err(PrivacyError::Forbidden);
        }
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_opt(
                "SELECT auth_epoch, privacy_restriction_active, privacy_erasure_pending,
                    is_banned
                 FROM users WHERE universe_id = $1 AND id = $2",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        if row.get::<_, i64>("auth_epoch") != presented_auth_epoch {
            return Ok(PrivacyAuthGuard::StaleEpoch);
        }
        if row.get::<_, bool>("privacy_restriction_active")
            || row.get::<_, bool>("privacy_erasure_pending")
            || row.get::<_, bool>("is_banned")
        {
            return Ok(PrivacyAuthGuard::Restricted);
        }
        Ok(PrivacyAuthGuard::Allowed)
    }
}

#[allow(clippy::too_many_arguments)]
async fn insert_restriction_event(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    request_id: Option<i32>,
    action: &str,
    actor_type: &str,
    actor_user_id: Option<i32>,
    reason_code: &str,
) -> Result<(), PrivacyError> {
    transaction
        .execute(
            "INSERT INTO privacy_restriction_events (
                universe_id, user_id, request_id, action, actor_type,
                actor_user_id, reason_code
             ) VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[
                &universe_id,
                &user_id,
                &request_id,
                &action,
                &actor_type,
                &actor_user_id,
                &reason_code,
            ],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}
