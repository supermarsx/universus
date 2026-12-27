//! Subject-access export.

use tokio_postgres::types::Json;
use tokio_postgres::IsolationLevel;

use super::erasure::refuse_unlisted_tables;
use super::inventory::{Export, DATA_INVENTORY, NOT_IN_USE};
use super::jobs::{
    lock_request_and_job, mark_job_delivered, set_actor, validate_job_lease,
    validate_request_for_job,
};
use super::types::{database_error, PreparedExportArtifact, PrivacyError};
use crate::Database;

/// 64 files of 16 MiB. A larger export is a fault, not a cut file.
pub const EXPORT_MAX_PARTS: usize = 64;

impl Database {
    /// Everything the inventory lists for an account, one array for each table.
    ///
    /// Secrets never enter it: password hashes, tokens, digests and the second
    /// factor. Neither do battle seeds, notes of the staff and facts about other
    /// players in shared records.
    pub async fn privacy_export_snapshot(
        &self,
        universe_id: i64,
        user_id: i32,
    ) -> Result<serde_json::Value, PrivacyError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        // One picture of all tables.
        let transaction = client
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await
            .map_err(database_error)?;
        refuse_unlisted_tables(&transaction).await?;
        let generated_at: i64 = transaction
            .query_opt(
                "SELECT unix_seconds(clock_timestamp())
                 FROM users WHERE universe_id = $1 AND id = $2",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?
            .get(0);

        let mut export = export_player(&transaction, user_id, generated_at).await?;
        // Never follow a link upwards. A seasonal character cannot export its
        // owner's account or another character via the character's own session.
        let mut characters = Vec::new();
        for row in transaction
            .query(
                "SELECT id FROM users WHERE season_owner_id=$1 AND privacy_erased_at IS NULL
                 ORDER BY id",
                &[&user_id],
            )
            .await
            .map_err(database_error)?
        {
            let id: i32 = row.get(0);
            let mut character = export_player(&transaction, id, generated_at).await?;
            // Keep each table splittable by the export worker. A whole character
            // can exceed the size of one attachment, even when each record fits.
            let prefix = format!("season-{id}-");
            if let Some(fields) = character.as_object_mut() {
                let profile = fields.remove("profile").unwrap_or_default();
                let summary = fields.remove("summary").unwrap_or_default();
                characters.push(serde_json::json!({
                    "profile": profile, "summary": summary, "sectionPrefix": prefix
                }));
                for (section, value) in fields {
                    if value.as_array().is_some_and(|records| !records.is_empty())
                        && section != "notIncluded"
                    {
                        export[format!("{prefix}{section}")] = value.take();
                    }
                }
            }
        }
        if !characters.is_empty() {
            export["seasonCharacters"] = serde_json::Value::Array(characters);
        }
        Ok(export)
    }

    pub async fn complete_privacy_export_job(
        &self,
        job_id: i64,
        worker_id: &str,
        artifact: PreparedExportArtifact,
    ) -> Result<bool, PrivacyError> {
        self.complete_privacy_export_job_in_parts(job_id, worker_id, vec![artifact])
            .await
    }

    /// The files of one export. The player downloads them one by one.
    pub async fn complete_privacy_export_job_in_parts(
        &self,
        job_id: i64,
        worker_id: &str,
        artifacts: Vec<PreparedExportArtifact>,
    ) -> Result<bool, PrivacyError> {
        if artifacts.is_empty() || artifacts.len() > EXPORT_MAX_PARTS {
            return Err(PrivacyError::InvalidInput(
                "the number of export files is invalid",
            ));
        }
        artifacts.iter().try_for_each(validate_export_artifact)?;
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        set_actor(&transaction, "worker", None, "export_prepared").await?;
        let Some((request, job)) = lock_request_and_job(&transaction, job_id).await? else {
            return Err(PrivacyError::NotFound);
        };
        if job.status == "delivered" {
            return Ok(false);
        }
        validate_job_lease(&job, worker_id, "privacy.export.prepare")?;
        validate_request_for_job(&request, "privacy.export.prepare")?;
        for (part, artifact) in (1i32..).zip(&artifacts) {
            transaction
                .execute(
                    "INSERT INTO privacy_export_artifacts (
                        request_id, universe_id, user_id, ciphertext, encryption_key_id,
                        encryption_nonce, plaintext_sha256, plaintext_size, expires_at, part
                     ) VALUES (
                        $1, $2, $3, $4, $5, $6, $7, $8,
                        now() + ($9::BIGINT * interval '1 second'), $10
                     )
                     ON CONFLICT (request_id, part) DO NOTHING",
                    &[
                        &job.request_id,
                        &job.universe_id,
                        &job.user_id,
                        &artifact.ciphertext.as_slice(),
                        &artifact.encryption_key_id.trim(),
                        &artifact.encryption_nonce.as_slice(),
                        &artifact.plaintext_sha256.as_slice(),
                        &artifact.plaintext_size,
                        &artifact.expires_in_seconds,
                        &part,
                    ],
                )
                .await
                .map_err(database_error)?;
        }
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
}

fn validate_export_artifact(artifact: &PreparedExportArtifact) -> Result<(), PrivacyError> {
    if artifact.ciphertext.is_empty()
        || artifact.encryption_key_id.trim().is_empty()
        || artifact.plaintext_size < 0
        || artifact.plaintext_size as usize == 0
        || !(60..=30 * 24 * 60 * 60).contains(&artifact.expires_in_seconds)
    {
        return Err(PrivacyError::InvalidInput(
            "export artifact metadata is invalid",
        ));
    }
    Ok(())
}

fn scrub_forbidden_export_fields(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(values) => {
            for value in values {
                scrub_forbidden_export_fields(value);
            }
        }
        serde_json::Value::Object(fields) => {
            fields.retain(|name, _| !forbidden_export_field(name));
            for value in fields.values_mut() {
                scrub_forbidden_export_fields(value);
            }
        }
        _ => {}
    }
}

fn forbidden_export_field(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase();
    normalized.contains("password")
        || normalized.contains("secret")
        || normalized.contains("token")
        || matches!(
            normalized.as_str(),
            "backup_codes"
                | "requester_ip_digest"
                | "proof_digest"
                | "request_payload_ciphertext"
                | "payload_key_id"
                | "payload_nonce"
                | "payload_sha256"
                | "stripe_payment_intent_id"
                | "stripe_charge_id"
                | "lease_owner"
                | "lease_expires_at"
                | "attempt_count"
                | "max_attempts"
                | "last_error_code"
                | "resolution_seed"
                | "battle_seed"
                | "request_fingerprint"
                | "counter_espionage_chance"
                | "resolution_owner"
                | "resolution_expires_at"
                | "resolution_started_at"
                | "claim_attempt"
                | "failed_attempts"
                | "retry_at"
                | "admin_notes"
                | "admin_flags"
                | "monitoring_status"
                | "auto_application_notes"
                | "auto_accept_min_score"
                | "auto_reject_below_score"
                | "flag_reason"
                | "flagged_by"
        )
}

async fn export_player(
    transaction: &tokio_postgres::Transaction<'_>,
    user_id: i32,
    generated_at: i64,
) -> Result<serde_json::Value, PrivacyError> {
    let mut export = serde_json::Map::new();
    let mut summary = Vec::new();
    for table in DATA_INVENTORY {
        let Some((section, sql)) = table.export_sql() else {
            continue;
        };
        let mut rows: Vec<serde_json::Value> = transaction
            .query(&sql, &[&user_id])
            .await
            .map_err(|error| {
                tracing::error!(table = table.name, "an export could not read a table");
                database_error(error)
            })?
            .iter()
            .map(|row| row.get::<_, Json<serde_json::Value>>(0).0)
            .collect();
        rows.iter_mut().for_each(scrub_forbidden_export_fields);
        summary.push(serde_json::json!({
            "section": section,
            "contains": if table.why == NOT_IN_USE { "Records of an older version." }
                        else { table.why },
            "records": rows.len(),
        }));
        let value = if table.name == "users" {
            rows.pop().unwrap_or_default()
        } else {
            serde_json::Value::Array(rows)
        };
        export.insert(section.to_string(), value);
    }
    export.insert("schemaVersion".to_string(), serde_json::json!(2));
    export.insert(
        "generatedAtUnix".to_string(),
        serde_json::json!(generated_at),
    );
    // For people: what the sections are and how much is in them.
    export.insert("summary".to_string(), summary.into());
    export.insert(
        "notIncluded".to_string(),
        DATA_INVENTORY
            .iter()
            .filter(|table| table.is_personal())
            .filter_map(|table| match table.export {
                Export::Nothing(reason) => {
                    Some(serde_json::json!({"about": table.why, "reason": reason}))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .into(),
    );
    Ok(serde_json::Value::Object(export))
}
