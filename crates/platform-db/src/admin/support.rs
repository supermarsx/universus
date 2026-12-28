//! A receipt records what the player submitted, independently of staff decisions.
//! Resolving a case never invokes payments, account erasure or other game actions.
use super::{Done, Work};
use crate::{Database, StaffError};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SupportInput {
    pub category: String,
    pub subject: Option<String>,
    pub order_id: Option<i64>,
    pub contract: Option<String>,
    pub details: Option<String>,
    pub full_name: Option<String>,
    pub confirmation_email: Option<String>,
}

fn field(text: Option<&str>, max: usize, multiline: bool) -> Result<&str, StaffError> {
    let value = text.unwrap_or_default().trim();
    if value.chars().count() > max
        || value
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\r' | '\n' | '\t')))
    {
        return Err(StaffError::Invalid("input"));
    }
    Ok(value)
}

fn case_subject<'a>(category: &'a str, requested: Option<&'a str>) -> Result<&'a str, StaffError> {
    let subject = requested.unwrap_or(match category {
        "withdrawal" | "refund" | "nonconformity" => category,
        _ => "other",
    });
    let valid = match category {
        "withdrawal" | "refund" | "nonconformity" => subject == category,
        "sales" => matches!(
            subject,
            "payment_error"
                | "duplicate_charge"
                | "missing_delivery"
                | "unauthorized_charge"
                | "other"
        ),
        "privacy" => matches!(
            subject,
            "access"
                | "correction"
                | "erasure"
                | "portability"
                | "restriction"
                | "objection"
                | "consent"
                | "other"
        ),
        "abuse" => matches!(
            subject,
            "harassment"
                | "cheating"
                | "impersonation"
                | "phishing"
                | "spam"
                | "inappropriate_content"
                | "other"
        ),
        "other" => matches!(subject, "account" | "technical" | "gameplay" | "other"),
        _ => false,
    };
    valid.then_some(subject).ok_or(StaffError::Invalid("input"))
}

fn valid_status(status: &str) -> bool {
    matches!(status, "open" | "reviewing" | "resolved" | "declined")
}

const CASE: &str = "jsonb_build_object(
    'id', c.id, 'category', c.category, 'subject', c.subject, 'orderId', c.order_id,
    'contract', c.contract, 'details', c.details, 'fullName', c.full_name,
    'confirmationEmail', c.confirmation_email, 'emailQueued', c.email_queued, 'status', c.status, 'response', c.response,
    'submittedAt', unix_seconds(c.submitted_at), 'updatedAt', unix_seconds(c.updated_at),
    'acknowledgedAt', unix_seconds(c.acknowledged_at), 'dueAt', unix_seconds(c.due_at))";

impl Database {
    pub async fn submit_support_case(
        &self,
        user: i32,
        input: SupportInput,
    ) -> Result<Value, StaffError> {
        let contract = field(input.contract.as_deref(), 240, false)?;
        let details = field(input.details.as_deref(), 2000, true)?;
        let full_name = field(input.full_name.as_deref(), 150, false)?;
        let email = field(input.confirmation_email.as_deref(), 254, false)?;
        let subject = case_subject(&input.category, input.subject.as_deref())?;
        if (input.category == "withdrawal"
            && (full_name.is_empty()
                || email.is_empty()
                || (contract.is_empty() && input.order_id.is_none())))
            || (!email.is_empty()
                && (email.chars().any(char::is_whitespace)
                    || !email.split_once('@').is_some_and(|(local, domain)| {
                        !local.is_empty()
                            && !domain.contains('@')
                            && domain.contains('.')
                            && !domain.starts_with('.')
                            && !domain.ends_with('.')
                    })))
        {
            return Err(StaffError::Invalid("input"));
        }
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let account = tx.query_opt("SELECT universe_id, email_verified AND lower(email) = lower($2) FROM users WHERE id=$1 AND privacy_erased_at IS NULL
            AND season_owner_id IS NULL AND NOT is_bot FOR UPDATE", &[&user,&email]).await?.ok_or(StaffError::NotFound)?;
        let universe: i64 = account.get(0);
        let receipt_key = crate::CommunicationEvidenceKey::from_env()
            .ok()
            .filter(|_| {
                input.category == "withdrawal" && account.get::<_, Option<bool>>(1) == Some(true)
            });
        if let Some(order) = input.order_id {
            if tx.query_opt("SELECT 1 FROM payment_orders WHERE id=$1 AND user_id=$2 AND universe_id=$3 FOR SHARE",
                &[&order,&user,&universe]).await?.is_none() {
                return Err(StaffError::Invalid("input"));
            }
        }
        let values: &[&(dyn tokio_postgres::types::ToSql + Sync)] = &[
            &user,
            &universe,
            &input.category,
            &input.order_id,
            &contract,
            &details,
            &full_name,
            &email,
            &subject,
        ];
        // Serialize double taps and immediate retries on the account lock.
        if let Some(row) = tx.query_opt(&format!("SELECT {CASE} FROM support_cases c WHERE user_id=$1 AND universe_id=$2
            AND category=$3 AND order_id IS NOT DISTINCT FROM $4 AND contract=$5 AND details=$6 AND full_name=$7
            AND confirmation_email=$8 AND subject=$9 AND submitted_at > now()-interval '1 minute' ORDER BY id DESC LIMIT 1"), values).await? {
            return Ok(row.get(0));
        }
        if tx.query_one("SELECT count(*) >= 12 FROM support_cases WHERE user_id=$1 AND submitted_at > now()-interval '1 hour'", &[&user]).await?.get::<_,bool>(0) {
            return Err(StaffError::Conflict("too_many_attempts"));
        }
        let queued = receipt_key.is_some();
        let mut values = values.to_vec();
        values.push(&queued);
        let receipt:Value = tx.query_one(&format!("INSERT INTO support_cases AS c
            (user_id,universe_id,category,order_id,contract,details,full_name,confirmation_email,subject,email_queued,due_at)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,CASE WHEN $3='privacy' THEN (now() AT TIME ZONE 'UTC' + interval '1 month') AT TIME ZONE 'UTC'
                WHEN $3 IN ('withdrawal','refund','nonconformity','sales') THEN now()+interval '336 hours' END) RETURNING {CASE}"),&values).await?.get(0);
        if let Some(key) = receipt_key {
            let id = receipt["id"].as_i64().ok_or(StaffError::NotFound)?;
            let actor = key.evidence_hmac("communication.actor", "service:support");
            tx.execute("WITH queued AS (
                INSERT INTO communication_outbox (universe_id,user_id,channel,category,template_key,payload_identity,idempotency_key)
                VALUES ($1,$2,'email','transactional','withdrawal_receipt',$3,$4)
                RETURNING id, universe_id, channel, category, state, attempts)
                INSERT INTO communication_outbox_events (outbox_id,universe_id,channel,category,event_type,state,attempt,actor_subject_hmac)
                SELECT id,universe_id,channel,category,'enqueued',state,attempts,$5 FROM queued",
                &[&universe,&user,&format!("transaction:{id}"),&format!("withdrawal.receipt.{id}"),&&actor[..]]).await?;
        }
        tx.commit().await?;
        Ok(receipt)
    }

    pub async fn support_cases(&self, user: i32) -> Result<Vec<Value>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query(
                &format!("SELECT {CASE} FROM support_cases c WHERE user_id=$1 ORDER BY id DESC"),
                &[&user],
            )
            .await?
            .iter()
            .map(|row| row.get(0))
            .collect())
    }

    pub async fn staff_support_cases(
        &self,
        universe: i64,
        status: Option<&str>,
        id: Option<i64>,
    ) -> Result<Vec<Value>, StaffError> {
        if status.is_some_and(|s| !valid_status(s)) {
            return Err(StaffError::Invalid("input"));
        }
        Ok(self.pool.get().await?.query(&format!("SELECT {CASE} || jsonb_build_object(
            'username',u.username,'userId',c.user_id,'universeId',c.universe_id)
            FROM support_cases c JOIN users u ON u.id=c.user_id
            WHERE c.universe_id=$1 AND ($2::TEXT IS NULL OR c.status=$2) AND ($3::BIGINT IS NULL OR c.id=$3)
            ORDER BY c.status IN ('resolved','declined'), c.id"), &[&universe,&status,&id]).await?.iter().map(|row|row.get(0)).collect())
    }
}

// Audit a digest, not a second copy of sensitive correspondence. The command
// cache also keeps only a case number, never the submitted personal data.
pub(super) async fn answer(
    work: &Work<'_>,
    id: i64,
    universe: i64,
    status: &str,
    response: &str,
) -> Result<Done, StaffError> {
    if work.actor.is_mcp() || work.actor.session_id().is_none() {
        return Err(StaffError::PermissionDenied);
    }
    let response = field(Some(response), 2000, true)?;
    if !valid_status(status) || (matches!(status, "resolved" | "declined") && response.is_empty()) {
        return Err(StaffError::Invalid("input"));
    }
    let row = work
        .transaction
        .query_opt(
            "SELECT status,response FROM support_cases WHERE id=$1 AND universe_id=$2 FOR UPDATE",
            &[&id, &universe],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let before_status: String = row.get(0);
    let before_response: String = row.get(1);
    if before_status == status && before_response == response {
        return Err(StaffError::Conflict("no_change"));
    }
    work.transaction
        .execute(
            "UPDATE support_cases SET status=$3,response=$4,updated_at=clock_timestamp()
        WHERE id=$1 AND universe_id=$2",
            &[&id, &universe, &status, &response],
        )
        .await?;
    let audit = |state: &str, text: &str| json!({"status":state, "responseDigest":format!("{:x}", Sha256::digest(text.as_bytes()))});
    Ok(Done {
        before: audit(&before_status, &before_response),
        after: audit(status, response),
        answer: json!({"id":id,"universeId":universe}),
    })
}
