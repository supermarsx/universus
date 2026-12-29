//! Both authenticated players may withdraw consent. Staff receive a linked
//! evidence row, not free-form text purporting to prove another user's wishes.
//! This feature has no authority to move assets or change an account.
use crate::{Database, StaffError};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum HandoverAction {
    Offer { player: String },
    Accept { id: i64 },
    Revoke { id: i64 },
}

const DENIED: StaffError = StaffError::Conflict("handover_unavailable");

impl Database {
    pub async fn handover_reviews(&self, user: i32) -> Result<Value, StaffError> {
        let client = self.pool.get().await?;
        let row=client.query_one(
            "SELECT fair_play_value(p.universe_id,'handover_enabled')::boolean,
                    fair_play_value(p.universe_id,'handover_recipient_days')::integer,
                    fair_play_value(p.universe_id,'handover_cooldown_days')::integer,
                    COALESCE((SELECT jsonb_agg(jsonb_build_object(
                        'id',h.id,'outgoing',p.id=h.owner_id,'player',other.username,
                        'expiresAt',unix_seconds(h.expires_at),'caseId',h.case_id,
                        'revoked',h.revoked_at IS NOT NULL,'expired',h.expires_at<=statement_timestamp(),
                        'status',c.status,'accepted',h.accepted_at IS NOT NULL,
                        'valid',h.owner_epoch=owner.auth_epoch AND (h.recipient_epoch IS NULL OR h.recipient_epoch=recipient.auth_epoch)
                        ) ORDER BY h.id DESC)
                       FROM handover_reviews h JOIN users owner ON owner.id=h.owner_id
                       JOIN users recipient ON recipient.id=h.recipient_id
                       JOIN users other ON other.id=CASE WHEN h.owner_id=p.id THEN h.recipient_id ELSE h.owner_id END
                       LEFT JOIN support_cases c ON c.id=h.case_id
                       WHERE p.id IN (h.owner_id,h.recipient_id) AND h.universe_id=p.universe_id
                         AND (h.expires_at>statement_timestamp() OR h.requested_at>statement_timestamp()-INTERVAL '30 days')
                    ),'[]'::jsonb)
             FROM users p WHERE p.id=$1",&[&user]).await?;
        Ok(
            json!({"enabled":row.get::<_,bool>(0),"recipientDays":row.get::<_,i32>(1),
            "cooldownDays":row.get::<_,i32>(2),"requests":row.get::<_,Value>(3)}),
        )
    }

    pub async fn handover_action(
        &self,
        user: i32,
        action: HandoverAction,
    ) -> Result<Value, StaffError> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        if let HandoverAction::Revoke { id } = action {
            // Withdrawal remains available after policy changes or completion
            // of staff review. Retain the original receipt and decision.
            if tx
                .execute(
                    "UPDATE handover_reviews SET revoked_at=clock_timestamp(),revoked_by=$2
                WHERE id=$1 AND $2 IN (owner_id,recipient_id) AND revoked_at IS NULL
                  AND universe_id=(SELECT universe_id FROM users WHERE id=$2)",
                    &[&id, &user],
                )
                .await?
                != 1
            {
                return Err(DENIED);
            }
            tx.commit().await?;
            return Ok(json!({"id":id,"revoked":true}));
        }
        let (owner, recipient, request) = match action {
            HandoverAction::Offer { player } => {
                let name = player.trim();
                if name.is_empty() || name.len() > 32 {
                    return Err(DENIED);
                }
                let id: i32 = tx
                    .query_opt(
                        "SELECT other.id FROM users p JOIN users other USING(universe_id)
                    WHERE p.id=$1 AND lower(other.username)=lower($2) AND other.id<>p.id",
                        &[&user, &name],
                    )
                    .await?
                    .ok_or(DENIED)?
                    .get(0);
                (user, id, None)
            }
            HandoverAction::Accept { id } => {
                let owner: i32 = tx
                    .query_opt(
                        "SELECT owner_id FROM handover_reviews WHERE id=$1 AND recipient_id=$2",
                        &[&id, &user],
                    )
                    .await?
                    .ok_or(DENIED)?
                    .get(0);
                (owner, user, Some(id))
            }
            HandoverAction::Revoke { .. } => return Err(DENIED),
        };
        // Account locks serialize competing offers and acceptance with new
        // fleet launches. Check eligibility afresh on both consent actions.
        tx.query(
            "SELECT id FROM users WHERE id IN ($1,$2) ORDER BY id FOR NO KEY UPDATE",
            &[&owner, &recipient],
        )
        .await?;
        let row=tx.query_opt(
            "SELECT a.universe_id,a.auth_epoch,b.auth_epoch FROM users a JOIN users b USING(universe_id)
             WHERE a.id=$1 AND b.id=$2 AND fair_play_value(a.universe_id,'handover_enabled')::boolean
               AND handover_eligible(a.id,a.universe_id,false) AND handover_eligible(b.id,b.universe_id,true)
               AND NOT EXISTS(SELECT FROM handover_reviews r
                   WHERE (r.owner_id IN ($1,$2) OR r.recipient_id IN ($1,$2))
                   AND r.accepted_at + make_interval(days=>fair_play_value(a.universe_id,'handover_cooldown_days')::int)>statement_timestamp())
               AND NOT EXISTS(SELECT FROM handover_reviews r WHERE r.owner_id IN ($1,$2)
                  AND r.revoked_at IS NULL AND r.expires_at>statement_timestamp()
                  AND r.id IS DISTINCT FROM $3::bigint)",
            &[&owner,&recipient,&request]).await?.ok_or(DENIED)?;
        let world: i64 = row.get(0);
        let epoch: i64 = row.get(1);
        let target_epoch: i64 = row.get(2);
        let result = if let Some(id) = request {
            let case: i64 = tx
                .query_one(
                    "INSERT INTO support_cases(universe_id,user_id,category,subject)
                VALUES($1,$2,'other','account') RETURNING id",
                    &[&world, &owner],
                )
                .await?
                .get(0);
            if tx.execute("UPDATE handover_reviews SET accepted_at=clock_timestamp(),case_id=$5,recipient_epoch=$6
                WHERE id=$1 AND recipient_id=$2 AND universe_id=$3 AND owner_epoch=$4 AND accepted_at IS NULL
                  AND revoked_at IS NULL AND expires_at>clock_timestamp()",
                &[&id,&recipient,&world,&epoch,&case,&target_epoch]).await?!=1 {return Err(DENIED);}
            tx.execute(
                "UPDATE handover_reviews SET revoked_at=clock_timestamp(),revoked_by=$2
                 WHERE id<>$1 AND recipient_id=$2 AND revoked_at IS NULL AND accepted_at IS NULL
                   AND expires_at>statement_timestamp()",
                &[&id, &recipient],
            )
            .await?;
            json!({"id":id,"caseId":case})
        } else {
            let id:i64=tx.query_opt("INSERT INTO handover_reviews(universe_id,owner_id,recipient_id,owner_epoch)
                SELECT $1,$2,$3,$4 WHERE (SELECT count(*) FROM handover_reviews WHERE owner_id=$2
                    AND requested_at>statement_timestamp()-INTERVAL '24 hours')<3
                AND (SELECT count(*) FROM handover_reviews WHERE recipient_id=$3 AND revoked_at IS NULL
                    AND expires_at>statement_timestamp())<10 RETURNING id",
                &[&world,&owner,&recipient,&epoch]).await?.ok_or(DENIED)?.get(0);
            json!({"id":id})
        };
        tx.commit().await?;
        Ok(result)
    }
}
