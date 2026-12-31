//! Scheduled announcements and optional Dark Matter rewards, scoped to one universe.
use super::grants::Amount;
use super::{Done, Work};
use crate::{Database, StaffError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

// 9999-12-31 23:59:59 UTC. Only a missing deadline maps to this timestamp.
const OPEN_END: i64 = 253_402_300_799;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum EventCondition {
    Single(EventLeaf),
    Group {
        mode: String,
        conditions: Vec<EventLeaf>,
        #[serde(default)]
        latch: bool,
    },
}

impl EventCondition {
    fn valid(&self) -> bool {
        match self {
            Self::Single(leaf) => leaf.valid(),
            Self::Group {
                mode, conditions, ..
            } => {
                matches!(mode.as_str(), "all" | "any")
                    && (2..=8).contains(&conditions.len())
                    && conditions.iter().all(|leaf| !leaf.latch && leaf.valid())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventLeaf {
    metric: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    players: Option<i64>,
    #[serde(default)]
    latch: bool,
}

impl EventLeaf {
    fn valid(&self) -> bool {
        let limit = match self.metric.as_str() {
            "utcHour" if self.players.is_none() => 23,
            "population" if self.players.is_none() => 1_000_000_000_000,
            "total" | "economy" | "research" | "military"
                if (1..=1_000_000_000).contains(&self.players.unwrap_or(1)) =>
            {
                1_000_000_000_000
            }
            _ => return false,
        };
        let (lo, hi) = (self.min.unwrap_or(0), self.max.unwrap_or(limit));
        (self.min.is_some() || self.max.is_some()) && 0 <= lo && lo <= hi && hi <= limit
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimedPlayerEvent {
    pub universe_id: i64,
    pub title: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announce_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<EventCondition>,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub reward_dm: i32,
    pub player_ids: Vec<i32>,
    #[serde(default)]
    pub rule_overrides: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default = "published")]
    pub enabled: bool,
}

// Keep existing clients and pending grants published by default.
fn published() -> bool {
    true
}

fn grant_amount(reward_dm: i32, recipients: usize) -> Option<Amount> {
    let reward = i64::from(reward_dm);
    if recipients == 0 {
        Amount::for_everybody(reward)
    } else {
        Amount::once(reward * recipients as i64)
    }
}

async fn authorize(work: &Work<'_>, universe_id: i64) -> Result<(), StaffError> {
    // Also recheck the original requester if this was a pending grant.
    if work.actor.session_id().is_none() || work.actor.is_mcp() {
        return Err(StaffError::PermissionDenied);
    }
    for staff in [Some(work.staff_id), work.approved_by]
        .into_iter()
        .flatten()
    {
        let allowed: bool = work
            .transaction
            .query_one(
                "SELECT staff_can($1,$2,'admin:manage') AND staff_can($1,$2,'game:events')",
                &[&staff, &universe_id],
            )
            .await?
            .get(0);
        if !allowed {
            return Err(StaffError::PermissionDenied);
        }
    }
    Ok(())
}

/// The settings writer lock taken by validate_event_rules lasts through the
/// insert/update. Two concurrent activations cannot both reserve the same key.
async fn check_rules(
    work: &Work<'_>,
    universe_id: i64,
    rules: &Value,
    schedule: Option<(i64, i64)>,
    validate_values: bool,
) -> Result<Value, StaffError> {
    let (normalized, categories) =
        crate::config::validate_event_rules(work.transaction, universe_id, rules, validate_values)
            .await?;
    if categories.is_empty() {
        return Ok(normalized);
    }
    let mut permissions = vec!["game:config"];
    for category in categories {
        let permission = super::settings::category_permission(&category).as_str();
        if !permissions.contains(&permission) {
            permissions.push(permission);
        }
    }
    let staff: Vec<_> = std::iter::once(work.staff_id)
        .chain(work.approved_by)
        .collect();
    let allowed: bool = work
        .transaction
        .query_one(
            "SELECT NOT EXISTS (
            SELECT 1 FROM unnest($1::int[]) AS actor CROSS JOIN unnest($2::text[]) AS permission
            WHERE staff_can(actor,$3,permission) IS NOT TRUE
         )",
            &[&staff, &permissions, &universe_id],
        )
        .await?
        .get(0);
    if !allowed {
        return Err(StaffError::PermissionDenied);
    }
    if let Some((start, end)) = schedule {
        let conflict: bool = work
            .transaction
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM timed_player_events AS event
              WHERE universe_id=$1 AND enabled AND cancelled_at IS NULL
              AND starts_at < to_timestamp($3::bigint) AND ends_at > to_timestamp($2::bigint)
              AND ends_at > clock_timestamp()
              AND rule_overrides ?| ARRAY(SELECT jsonb_object_keys($4::jsonb)))",
                &[&universe_id, &start, &end, &normalized],
            )
            .await?
            .get(0);
        if conflict {
            return Err(StaffError::Conflict("event_rule_overlap"));
        }
    }
    Ok(normalized)
}

impl TimedPlayerEvent {
    pub(super) async fn amount(&self, work: &Work<'_>) -> Result<Option<Amount>, StaffError> {
        let now: i64 = work
            .transaction
            .query_one("SELECT unix_seconds(now())", &[])
            .await?
            .get(0);
        if self.condition.as_ref().is_some_and(|c| !c.valid())
            || self.starts_at < now - 300
            || self.starts_at > now + 365 * 86400
            || self
                .announce_at
                .is_some_and(|at| at < now - 300 || at >= self.starts_at)
            || self.ends_at.is_some_and(|end| {
                end <= now || end <= self.starts_at || end > self.starts_at + 30 * 86400
            })
            || !(0..=1000).contains(&self.reward_dm)
            || self.player_ids.len() > 100
        {
            return Err(StaffError::Invalid("input"));
        }
        Ok(if self.enabled {
            grant_amount(self.reward_dm, self.player_ids.len())
        } else {
            None
        })
    }

    pub(super) async fn create(&self, work: &Work<'_>) -> Result<Done, StaffError> {
        authorize(work, self.universe_id).await?;
        let title = self.title.trim();
        let message = game_messaging::check_profile_text(self.message.trim(), 2000)
            .map_err(|_| StaffError::Invalid("input"))?;
        if self.condition.as_ref().is_some_and(|c| !c.valid())
            || title.is_empty()
            || title.chars().any(char::is_control)
            || message.is_empty()
            || game_messaging::check_profile_text(title, 100).is_err()
        {
            return Err(StaffError::Invalid("input"));
        }
        let rules = self
            .rule_overrides
            .as_ref()
            .map_or_else(|| json!({}), |rules| json!(rules));
        if !self.player_ids.is_empty() && rules.as_object().is_some_and(|r| !r.is_empty()) {
            return Err(StaffError::Invalid("input"));
        }
        let end = self.ends_at.unwrap_or(OPEN_END);
        let rules = check_rules(
            work,
            self.universe_id,
            &rules,
            self.enabled.then_some((self.starts_at, end)),
            true,
        )
        .await?;
        validate_audience(work, self.universe_id, &self.player_ids, self.reward_dm).await?;
        // A grant can wait for approval beyond its start, but never past its end.
        let condition = self.condition.as_ref().map(|value| json!(value));
        let event=work.transaction.query_opt(
            "INSERT INTO timed_player_events(universe_id,title,message,starts_at,ends_at,reward_dm,player_ids,created_by,approved_by,enabled,rule_overrides,announce_at,activation_condition)
             SELECT id,$2,$3,to_timestamp($4::BIGINT),to_timestamp($5::BIGINT),$6,$7,$8,$9,$10,$11,to_timestamp($12::BIGINT),$13
             FROM universes WHERE id=$1 AND unix_seconds(now()) < $5::BIGINT RETURNING id,condition_met",
            &[&self.universe_id,&title,&message,&self.starts_at,&end,&self.reward_dm,&self.player_ids,&work.staff_id,&work.approved_by,&self.enabled,&rules,&self.announce_at,&condition])
            .await?.ok_or(StaffError::Conflict("state_changed"))?;
        let id: i32 = event.get(0);
        Ok(Done::new(
            Value::Null,
            json!({"id":id,"universeId":self.universe_id,
            "condition":condition,"conditionMet":event.get::<_,bool>(1),"title":title,"message":message,"announceAt":self.announce_at,"startsAt":self.starts_at,"endsAt":self.ends_at,
            "rewardDm":self.reward_dm,"playerIds":self.player_ids,"ruleOverrides":rules,"enabled":self.enabled,"cancelled":false,"claims":0}),
        ))
    }
}

async fn validate_audience(
    work: &Work<'_>,
    universe_id: i64,
    player_ids: &[i32],
    reward_dm: i32,
) -> Result<(), StaffError> {
    if !player_ids.is_empty() {
        // The count also rejects duplicate ids. Recheck under lock on approval.
        let rows=work.transaction.query(
                "SELECT id, same_household($3,id) OR COALESCE(same_household($4,id),FALSE) AS own,
                    staff_outranks($3,id,$2) AND ($4::INTEGER IS NULL OR staff_outranks($4,id,$2)) AS below
                 FROM users WHERE id=ANY($1) AND universe_id=$2 AND NOT is_bot
                   AND deleted_at IS NULL AND account_status IS DISTINCT FROM 'deleted'
                   AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending
                   AND NOT privacy_restriction_active AND NOT is_banned
                 ORDER BY id FOR SHARE",
                &[&player_ids,&universe_id,&work.staff_id,&work.approved_by]).await?;
        if rows.len() != player_ids.len() {
            return Err(StaffError::Invalid("input"));
        }
        if reward_dm > 0 {
            for row in rows {
                if row.get::<_, bool>("own") {
                    return Err(StaffError::OwnHousehold);
                }
                if !row.get::<_, bool>("below") {
                    return Err(StaffError::Outranked);
                }
            }
        }
    }
    Ok(())
}

pub(super) async fn activation_amount(
    work: &Work<'_>,
    universe_id: i64,
    id: i32,
    enabled: bool,
) -> Result<Option<Amount>, StaffError> {
    authorize(work, universe_id).await?;
    if !enabled {
        return Ok(None);
    }
    // The schedule and award are immutable. Privacy erasure can only reduce an audience.
    let row = work.transaction.query_opt(
        "SELECT reward_dm, cardinality(player_ids) FROM timed_player_events
         WHERE universe_id=$1 AND id=$2 AND NOT enabled AND cancelled_at IS NULL AND ends_at>clock_timestamp()",
        &[&universe_id,&id]).await?.ok_or(StaffError::Conflict("state_changed"))?;
    Ok(grant_amount(row.get(0), row.get::<_, i32>(1) as usize))
}

pub(super) async fn set_enabled(
    work: &Work<'_>,
    universe_id: i64,
    id: i32,
    enabled: bool,
    expected_revision: Option<i32>,
) -> Result<Done, StaffError> {
    authorize(work, universe_id).await?;
    let row = work.transaction.query_opt(
        "SELECT revision,player_ids,reward_dm,title,unix_seconds(starts_at),unix_seconds(ends_at),rule_overrides
         FROM timed_player_events WHERE universe_id=$1 AND id=$2 AND enabled<>$3
         AND cancelled_at IS NULL AND ends_at>clock_timestamp()",
        &[&universe_id,&id,&enabled]).await?.ok_or(StaffError::Conflict("state_changed"))?;
    let revision: i32 = row.get(0);
    if expected_revision.is_some_and(|expected| expected != revision) {
        return Err(StaffError::Conflict("state_changed"));
    }
    let players: Vec<i32> = row.get(1);
    let reward: i32 = row.get(2);
    let rules: Value = row.get(6);
    if enabled && !players.is_empty() && rules.as_object().is_some_and(|r| !r.is_empty()) {
        return Err(StaffError::Invalid("input"));
    }
    let checked = check_rules(
        work,
        universe_id,
        &rules,
        enabled.then_some((row.get(4), row.get(5))),
        enabled,
    )
    .await?;
    if enabled && checked != rules {
        return Err(StaffError::Conflict("state_changed"));
    }
    let mut actors = Vec::new();
    if enabled {
        validate_audience(work, universe_id, &players, reward).await?;
        if reward > 0 {
            actors.push(work.staff_id);
            actors.extend(work.approved_by);
        }
    }
    // Claim locks the player before the event. Keep that order here as well.
    let updated = work
        .transaction
        .execute(
            "UPDATE timed_player_events SET enabled=$3, revision=revision+1,
         activation_staff=ARRAY(SELECT DISTINCT unnest(activation_staff || $5::integer[]))
         WHERE universe_id=$1 AND id=$2 AND revision=$4 AND cancelled_at IS NULL
           AND ends_at>clock_timestamp() AND player_ids=$6",
            &[&universe_id, &id, &enabled, &revision, &actors, &players],
        )
        .await?;
    if updated != 1 {
        return Err(StaffError::Conflict("state_changed"));
    }
    let end: i64 = row.get(5);
    Ok(Done::new(
        json!({"id":id,"enabled":!enabled,"revision":revision,"ruleOverrides":rules}),
        json!({"id":id,"universeId":universe_id,"enabled":enabled,"revision":revision+1,
            "title":row.get::<_,String>(3),"startsAt":row.get::<_,i64>(4),"endsAt":(end != OPEN_END).then_some(end),
            "rewardDm":reward,"playerIds":players,"ruleOverrides":rules}),
    ))
}

pub(super) async fn cancel(work: &Work<'_>, universe_id: i64, id: i32) -> Result<Done, StaffError> {
    authorize(work, universe_id).await?;
    let rules:Value=work.transaction.query_opt(
        "SELECT rule_overrides FROM timed_player_events WHERE universe_id=$1 AND id=$2 AND cancelled_at IS NULL AND ends_at>clock_timestamp()",
        &[&universe_id,&id],
    ).await?.ok_or(StaffError::Conflict("state_changed"))?.get(0);
    check_rules(work, universe_id, &rules, None, false).await?;
    if work
        .transaction
        .execute(
            "UPDATE timed_player_events SET cancelled_at=clock_timestamp(),cancelled_by=$3
         WHERE universe_id=$1 AND id=$2 AND cancelled_at IS NULL AND ends_at>clock_timestamp()",
            &[&universe_id, &id, &work.staff_id],
        )
        .await?
        != 1
    {
        return Err(StaffError::Conflict("state_changed"));
    }
    Ok(Done::new(
        json!({"id":id,"ruleOverrides":rules,"cancelled":false}),
        json!({"id":id,"universeId":universe_id,"ruleOverrides":rules,"cancelled":true}),
    ))
}

impl Database {
    /// Lightweight discovery only. Audience eligibility and reward-specific
    /// authority are checked again under lock when the event is written.
    pub async fn event_recipients(
        &self,
        universe_id: i64,
        mentions: Option<&str>,
        prefix: Option<&str>,
    ) -> Result<Vec<Value>, StaffError> {
        let valid = |name: &str, min| {
            (min..=32).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        };
        // Match the eligibility check in validate_audience. The explicit
        // positive scope enables the partial username index from step 387.
        const BASE: &str =
            "SELECT jsonb_build_object('id',id,'username',username,'universeId',universe_id)
            FROM users WHERE universe_id=$1 AND universe_id>0 AND NOT is_bot
              AND deleted_at IS NULL AND account_status IS DISTINCT FROM 'deleted'
              AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending
              AND NOT privacy_restriction_active AND NOT is_banned";
        let rows = match (mentions, prefix) {
            (Some(csv), None) => {
                let names: Vec<_> = csv.split(',').take(101).map(str::trim).collect();
                if names.len() > 100 || !names.iter().all(|name| valid(name, 3)) {
                    return Err(StaffError::Invalid("input"));
                }
                // Never truncate an ambiguous exact match into a unique one.
                self.pool
                    .get()
                    .await?
                    .query(
                        &format!(
                            r#"{BASE} AND lower(username) COLLATE "C" = ANY(
                        ARRAY(SELECT lower(name) FROM unnest($2::text[]) AS names(name)))
                        ORDER BY lower(username) COLLATE "C", id LIMIT 101"#
                        ),
                        &[&universe_id, &names],
                    )
                    .await?
            }
            (None, Some(term)) if valid(term, 2) => {
                // A half-open range keeps underscores literal and permits an
                // index seek even with a generic prepared query plan.
                self.pool.get().await?.query(
                    &format!(r#"{BASE} AND lower(username) COLLATE "C" >= lower($2)
                      AND lower(username) COLLATE "C" < left(lower($2),-1) || chr(ascii(right(lower($2),1))+1)
                      ORDER BY lower(username) COLLATE "C", id LIMIT 8"#),
                    &[&universe_id,&term]).await?
            }
            _ => return Err(StaffError::Invalid("input")),
        };
        if rows.len() > 100 {
            return Err(StaffError::Invalid("input"));
        }
        Ok(rows.into_iter().map(|row| row.get(0)).collect())
    }

    pub async fn timed_events_for_staff(&self, universe_id: i64) -> Result<Vec<Value>, StaffError> {
        let client = self.pool.get().await?;
        let rows=client.query(
            "SELECT jsonb_build_object('id',id,'universeId',universe_id,'title',title,
                 'condition',activation_condition,'conditionMet',condition_met,'message',message,'announceAt',unix_seconds(announce_at),'startsAt',unix_seconds(starts_at),'endsAt',NULLIF(unix_seconds(ends_at),253402300799),
                 'rewardDm',reward_dm,'playerIds',player_ids,'ruleOverrides',rule_overrides,'enabled',enabled,'cancelled',cancelled_at IS NOT NULL,
                 'claims',(SELECT count(*) FROM dark_matter_ledger WHERE kind='player_event' AND reference=e.id::TEXT))
             FROM timed_player_events e WHERE universe_id=$1 ORDER BY starts_at DESC,id DESC",
            &[&universe_id]).await?;
        Ok(rows.into_iter().map(|row| row.get(0)).collect())
    }
}
