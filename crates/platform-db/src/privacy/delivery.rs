//! One-time delivery of export files.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use super::types::{
    database_error, encode_hex, fixed_array, ExportDeliveryGrant, ExportDownload, PrivacyError,
};
use crate::Database;

impl Database {
    pub async fn issue_export_delivery(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
        ttl_seconds: i64,
    ) -> Result<ExportDeliveryGrant, PrivacyError> {
        if !(60..=24 * 60 * 60).contains(&ttl_seconds) {
            return Err(PrivacyError::InvalidInput(
                "export token lifetime must be between one minute and one day",
            ));
        }
        let mut token_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut token_bytes);
        let token = URL_SAFE_NO_PAD.encode(token_bytes);
        let digest = Sha256::digest(token.as_bytes());
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let rows = transaction
            .query(
                "UPDATE privacy_export_artifacts AS artifact
                 SET download_token_digest = $4, token_issued_at = now(),
                     token_expires_at = LEAST(
                        artifact.expires_at,
                        now() + ($5::BIGINT * interval '1 second')
                     )
                 FROM gdpr_requests AS request
                 WHERE artifact.request_id = $1
                   AND artifact.universe_id = $2 AND artifact.user_id = $3
                   AND request.id = artifact.request_id
                   AND request.universe_id = artifact.universe_id
                   AND request.user_id = artifact.user_id
                   AND request.status = 'completed'
                   AND request.legal_hold_active = FALSE
                   AND artifact.purged_at IS NULL
                   AND artifact.downloaded_at IS NULL
                   AND artifact.expires_at > now()
                 RETURNING artifact.part,
                    EXTRACT(EPOCH FROM artifact.token_expires_at)::BIGINT AS expires_at",
                &[
                    &request_id,
                    &universe_id,
                    &user_id,
                    &digest.as_slice(),
                    &ttl_seconds,
                ],
            )
            .await
            .map_err(database_error)?;
        let expires_at_unix = rows
            .iter()
            .map(|row| row.get("expires_at"))
            .min()
            .ok_or(PrivacyError::DeliveryDenied)?;
        let mut parts: Vec<i32> = rows.iter().map(|row| row.get("part")).collect();
        parts.sort_unstable();
        let delivery_dedupe = format!(
            "privacy-execution:{request_id}:export_delivery_issued:{}",
            encode_hex(&digest[..8])
        );
        transaction
            .execute(
                "INSERT INTO privacy_execution_events (
                    request_id, universe_id, user_id, action, actor_type,
                    actor_user_id, reason_code, field_names, dedupe_key
                 ) VALUES ($1, $2, $3, 'export_delivery_issued', 'user',
                    $3, 'export_delivery_issued', ARRAY[]::TEXT[], $4)
                 ON CONFLICT (dedupe_key) DO NOTHING",
                &[&request_id, &universe_id, &user_id, &delivery_dedupe],
            )
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        Ok(ExportDeliveryGrant {
            token,
            expires_at_unix,
            parts,
        })
    }

    /// Validates a one-time delivery grant and returns the encrypted artifact
    /// without consuming the grant. Callers must verify/decrypt the artifact
    /// successfully before calling [`Self::finalize_export_delivery`].
    pub async fn prepare_export_delivery(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
        token: &str,
    ) -> Result<ExportDownload, PrivacyError> {
        self.prepare_export_part(universe_id, user_id, request_id, 1, token)
            .await
    }

    /// One file of an export. All files of a grant share its token, and each can
    /// be downloaded once.
    pub async fn prepare_export_part(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
        part: i32,
        token: &str,
    ) -> Result<ExportDownload, PrivacyError> {
        if token.is_empty() || token.len() > 200 {
            return Err(PrivacyError::DeliveryDenied);
        }
        let candidate = Sha256::digest(token.as_bytes());
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_opt(
                "SELECT ciphertext, encryption_key_id, encryption_nonce,
                    plaintext_sha256, plaintext_size, download_token_digest,
                    format_version,
                    token_expires_at > now() AS token_current,
                    downloaded_at IS NULL AS not_downloaded,
                    purged_at IS NULL AND expires_at > now() AS artifact_current
                 FROM privacy_export_artifacts
                 WHERE request_id = $1 AND universe_id = $2 AND user_id = $3 AND part = $4",
                &[&request_id, &universe_id, &user_id, &part],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::DeliveryDenied)?;
        let stored: Option<Vec<u8>> = row.get("download_token_digest");
        let valid_digest = stored
            .as_deref()
            .filter(|value| value.len() == 32)
            .map(|value| candidate.as_slice().ct_eq(value).unwrap_u8() == 1)
            .unwrap_or(false);
        if !valid_digest
            || !row.get::<_, bool>("token_current")
            || !row.get::<_, bool>("not_downloaded")
            || !row.get::<_, bool>("artifact_current")
        {
            return Err(PrivacyError::DeliveryDenied);
        }
        let ciphertext: Option<Vec<u8>> = row.get("ciphertext");
        let key_id: Option<String> = row.get("encryption_key_id");
        let nonce: Option<Vec<u8>> = row.get("encryption_nonce");
        let plaintext_digest: Option<Vec<u8>> = row.get("plaintext_sha256");
        let download = ExportDownload {
            ciphertext: ciphertext.ok_or(PrivacyError::DeliveryDenied)?,
            encryption_key_id: key_id.ok_or(PrivacyError::DeliveryDenied)?,
            encryption_nonce: fixed_array::<12>(nonce.ok_or(PrivacyError::DeliveryDenied)?)?,
            plaintext_sha256: fixed_array::<32>(
                plaintext_digest.ok_or(PrivacyError::DeliveryDenied)?,
            )?,
            plaintext_size: row.get("plaintext_size"),
            format_version: row.get("format_version"),
        };
        Ok(download)
    }

    /// Atomically consumes a previously verified delivery grant. The digest
    /// comparison is repeated in the update so concurrent download attempts
    /// can prepare in parallel but only one can finalize and receive bytes.
    pub async fn finalize_export_delivery(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
        token: &str,
    ) -> Result<(), PrivacyError> {
        self.finalize_export_part(universe_id, user_id, request_id, 1, token)
            .await
    }

    pub async fn finalize_export_part(
        &self,
        universe_id: i64,
        user_id: i32,
        request_id: i32,
        part: i32,
        token: &str,
    ) -> Result<(), PrivacyError> {
        if token.is_empty() || token.len() > 200 {
            return Err(PrivacyError::DeliveryDenied);
        }
        let candidate = Sha256::digest(token.as_bytes());
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let consumed = transaction
            .execute(
                "UPDATE privacy_export_artifacts
                 SET downloaded_at = now(), download_token_digest = NULL,
                     token_issued_at = NULL, token_expires_at = NULL
                 WHERE request_id = $1 AND universe_id = $2 AND user_id = $3
                   AND downloaded_at IS NULL
                   AND download_token_digest = $4
                   AND token_expires_at > now()
                   AND purged_at IS NULL AND expires_at > now() AND part = $5",
                &[
                    &request_id,
                    &universe_id,
                    &user_id,
                    &candidate.as_slice(),
                    &part,
                ],
            )
            .await
            .map_err(database_error)?;
        if consumed != 1 {
            return Err(PrivacyError::DeliveryDenied);
        }
        let consume_dedupe = match part {
            1 => format!("privacy-execution:{request_id}:export_consumed"),
            _ => format!("privacy-execution:{request_id}:export_consumed:{part}"),
        };
        transaction
            .execute(
                "INSERT INTO privacy_execution_events (
                    request_id, universe_id, user_id, action, actor_type,
                    actor_user_id, reason_code, field_names, dedupe_key
                 ) VALUES ($1, $2, $3, 'export_consumed', 'user',
                    $3, 'export_consumed', ARRAY[]::TEXT[], $4)
                 ON CONFLICT (dedupe_key) DO NOTHING",
                &[&request_id, &universe_id, &user_id, &consume_dedupe],
            )
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        Ok(())
    }
}
