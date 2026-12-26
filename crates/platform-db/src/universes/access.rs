//! Registration policy and bounded invitation use. The caller holds the
//! universe lock for each write. No invitation digest enters either history.
use super::{UniverseChange, UniverseRow, UniverseWriteError};
use crate::{Database, DbResult};
use serde_json::{json, Value};
use tokio_postgres::Transaction;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UniverseInvitation {
    pub id: i64,
    pub expires_at: i64,
    pub max_uses: i32,
    pub uses: i32,
    pub revoked: bool,
}

impl Database {
    pub async fn universe_invitations(
        &self,
        universe_id: i64,
    ) -> DbResult<Vec<UniverseInvitation>> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        let rows = client
            .query(
                "SELECT id, EXTRACT(EPOCH FROM expires_at)::BIGINT AS expires_at,
                        max_uses, uses, revoked
                 FROM universe_invitations WHERE universe_id = $1 ORDER BY id DESC",
                &[&universe_id],
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(rows
            .iter()
            .map(|row| UniverseInvitation {
                id: row.get("id"),
                expires_at: row.get("expires_at"),
                max_uses: row.get("max_uses"),
                uses: row.get("uses"),
                revoked: row.get("revoked"),
            })
            .collect())
    }

    /// The database clock also decides whether play and signup are open.
    pub async fn pending_universe_launch(&self, universe_id: i64) -> DbResult<Option<i64>> {
        let client = self.pool.get().await.map_err(|e| e.to_string())?;
        client
            .query_one(
                "SELECT CASE WHEN launch_at > statement_timestamp()
                        THEN EXTRACT(EPOCH FROM launch_at)::BIGINT END
                 FROM universes WHERE id = $1",
                &[&universe_id],
            )
            .await
            .map(|row| row.get(0))
            .map_err(|e| e.to_string())
    }
}

pub(super) async fn apply_access(
    transaction: &Transaction<'_>,
    current: &UniverseRow,
    change: &UniverseChange,
) -> Result<(&'static str, Value, Value), UniverseWriteError> {
    let id = current.id;
    match change {
        UniverseChange::Access {
            launch_at,
            preregistration_open,
            invitation_only,
            show_selector_when_single,
        } => {
            if launch_at.is_some_and(|t| !(1..=253402300799).contains(&t))
                || (*preregistration_open && launch_at.is_none())
            {
                return Err(UniverseWriteError::Invalid("Invalid launch time".into()));
            }
            transaction
                .execute(
                    "UPDATE universes SET launch_at = to_timestamp($2::BIGINT::DOUBLE PRECISION),
                        preregistration_open = $3, invitation_only = $4,
                        show_selector_when_single = $5, updated_at = now()
                     WHERE id = $1",
                    &[
                        &id,
                        launch_at,
                        preregistration_open,
                        invitation_only,
                        show_selector_when_single,
                    ],
                )
                .await?;
            // Move each reserved home world's first production tick along
            // with a postponed, expedited or cancelled launch.
            if current.launch_pending && current.launch_at != *launch_at {
                transaction
                    .execute(
                        "UPDATE planets SET last_resource_update = GREATEST(clock_timestamp(),
                                to_timestamp($3::BIGINT::DOUBLE PRECISION))
                         WHERE universe_id = $1
                           AND last_resource_update = to_timestamp($2::BIGINT::DOUBLE PRECISION)",
                        &[&id, &current.launch_at, launch_at],
                    )
                    .await?;
            }
            Ok((
                "access",
                json!({
                    "launchAt": current.launch_at,
                    "preregistrationOpen": current.preregistration_open,
                    "invitationOnly": current.invitation_only,
                    "showSelectorWhenSingle": current.show_selector_when_single
                }),
                json!({
                    "launchAt": launch_at,
                    "preregistrationOpen": preregistration_open,
                    "invitationOnly": invitation_only,
                    "showSelectorWhenSingle": show_selector_when_single
                }),
            ))
        }
        UniverseChange::IssueInvitation {
            expires_at,
            max_uses,
            token_hash,
        } => {
            if !(1..=10000).contains(max_uses)
                || !(1..=253402300799).contains(expires_at)
                || token_hash.len() != 32
            {
                return Err(UniverseWriteError::Invalid("Invalid invitation".into()));
            }
            let invitation: i64 = transaction
                .query_opt(
                    "INSERT INTO universe_invitations(universe_id,expires_at,max_uses,token_hash)
                 SELECT $1,to_timestamp($2::BIGINT::DOUBLE PRECISION),$3,$4
                 WHERE to_timestamp($2::BIGINT::DOUBLE PRECISION)>clock_timestamp()
                 ON CONFLICT DO NOTHING RETURNING id",
                    &[&id, expires_at, max_uses, token_hash],
                )
                .await?
                .ok_or_else(|| {
                    UniverseWriteError::Invalid(
                        "Invitation must be new and expire in the future".into(),
                    )
                })?
                .get(0);
            Ok((
                "invitation_issued",
                Value::Null,
                json!({"id":invitation,"expiresAt":expires_at,"maxUses":max_uses}),
            ))
        }
        UniverseChange::RevokeInvitation { id: invitation } => {
            let changed = transaction
                .execute(
                    "UPDATE universe_invitations SET revoked = TRUE
                     WHERE universe_id = $1 AND id = $2 AND NOT revoked",
                    &[&id, invitation],
                )
                .await?;
            if changed != 1 {
                return Err(UniverseWriteError::NotFound);
            }
            Ok((
                "invitation_revoked",
                json!({"id":invitation,"revoked":false}),
                json!({"id":invitation,"revoked":true}),
            ))
        }
        _ => unreachable!(),
    }
}
