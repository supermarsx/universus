//! Processing restriction and the sign-in guard.

use super::jobs::{
    lock_request_and_job, mark_job_delivered, revoke_sessions, set_actor, validate_job_lease,
    validate_request_for_job,
};
use super::types::{database_error, PrivacyAuthGuard, PrivacyError};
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
            .map_err(database_error)?;
        revoke_sessions(&transaction, job.user_id).await?;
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
