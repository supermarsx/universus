//! Pacts and wars (ALL-008, ALL-009).
//!
//! A pact is a row of `diplomatic_relations` with status `alliance`, the lower
//! alliance number first. A war is a row of `alliance_wars`. A war counts
//! battles until `ends_at`, whether or not anything has closed it by then.

use std::time::SystemTime;

use game_alliance::{check_text, AllianceRight, DECLARATION_MAX_CHARS, WAR_DAYS};
use game_economy::Unit;
use tokio_postgres::Transaction;

use super::{
    lock_actor, member_ids, members::found, members_with_right, tell, tell_with, AllianceError,
    AllianceResult, Notice,
};
use crate::Database;

/// `diplomatic_proposals.proposed_status`.
const PACT: &str = "alliance";
const PEACE: &str = "neutral";

struct War {
    id: i32,
    attacker_id: i32,
    defender_id: i32,
    attacker_destroyed: i64,
    defender_destroyed: i64,
}

impl War {
    fn from_row(row: &tokio_postgres::Row) -> Self {
        Self {
            id: row.get("id"),
            attacker_id: row.get("attacker_alliance_id"),
            defender_id: row.get("defender_alliance_id"),
            attacker_destroyed: row.get("attacker_destroyed"),
            defender_destroyed: row.get("defender_destroyed"),
        }
    }

    /// Who destroyed more. `None` is a draw.
    fn winner(&self) -> Option<i32> {
        match self.attacker_destroyed.cmp(&self.defender_destroyed) {
            std::cmp::Ordering::Greater => Some(self.attacker_id),
            std::cmp::Ordering::Less => Some(self.defender_id),
            std::cmp::Ordering::Equal => None,
        }
    }
}

impl Database {
    /// Offers a pact. It starts when the other alliance accepts.
    pub async fn propose_alliance_pact(&self, user_id: i32, other_id: i32) -> AllianceResult<i32> {
        self.propose(user_id, other_id, PACT).await
    }

    /// Offers to end a war now.
    pub async fn propose_alliance_peace(&self, user_id: i32, other_id: i32) -> AllianceResult<i32> {
        self.propose(user_id, other_id, PEACE).await
    }

    async fn propose(&self, user_id: i32, other_id: i32, kind: &str) -> AllianceResult<i32> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, Some(other_id)).await?;
        actor.require(AllianceRight::ManageDiplomacy)?;
        require_shared_universe(&transaction, actor.alliance_id, other_id).await?;
        let at_war = open_war(&transaction, actor.alliance_id, other_id)
            .await?
            .is_some();
        if kind == PACT {
            if at_war {
                return Err(AllianceError::Conflict("Your alliances are at war"));
            }
            if has_pact(&transaction, actor.alliance_id, other_id).await? {
                return Err(AllianceError::Conflict("You already have a pact"));
            }
        } else if !at_war {
            return Err(AllianceError::Conflict("Your alliances are not at war"));
        }
        transaction
            .execute(
                "UPDATE diplomatic_proposals SET status = 'expired'
                 WHERE status = 'pending' AND expires_at <= CURRENT_TIMESTAMP
                   AND from_alliance_id IN ($1, $2) AND to_alliance_id IN ($1, $2)",
                &[&actor.alliance_id, &other_id],
            )
            .await?;
        let id = transaction
            .query_opt(
                "INSERT INTO diplomatic_proposals
                    (from_alliance_id, to_alliance_id, proposed_status, status, proposed_by)
                 VALUES ($1, $2, ($3::TEXT)::diplomatic_status, 'pending', $4)
                 ON CONFLICT DO NOTHING RETURNING id",
                &[&actor.alliance_id, &other_id, &kind, &user_id],
            )
            .await?
            .ok_or(AllianceError::Conflict(
                "One of you has already proposed this; it waits for an answer",
            ))?
            .get("id");
        let (event, message) = if kind == PACT {
            ("pact_proposed", format!("[{}] proposes a pact.", actor.tag))
        } else {
            (
                "peace_proposed",
                format!("[{}] proposes to end the war.", actor.tag),
            )
        };
        let recipients =
            members_with_right(&transaction, other_id, AllianceRight::ManageDiplomacy).await?;
        tell(
            &transaction,
            &recipients,
            &Notice {
                kind: "alliance_diplomacy",
                event,
                title: "Diplomatic proposal",
                message: &message,
                alliance_id: actor.alliance_id,
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(id)
    }

    pub async fn answer_alliance_proposal(
        &self,
        user_id: i32,
        proposal_id: i32,
        accept: bool,
    ) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let from_id = transaction
            .query_opt(
                "SELECT proposal.from_alliance_id FROM diplomatic_proposals AS proposal
                 JOIN alliance_members AS member ON member.alliance_id = proposal.to_alliance_id
                 WHERE proposal.id = $1 AND member.user_id = $2",
                &[&proposal_id, &user_id],
            )
            .await?
            .ok_or(AllianceError::NotFound("Proposal"))?
            .get::<_, i32>("from_alliance_id");
        let actor = lock_actor(&transaction, user_id, Some(from_id)).await?;
        actor.require(AllianceRight::ManageDiplomacy)?;
        let kind = transaction
            .query_opt(
                "UPDATE diplomatic_proposals
                 SET status = CASE WHEN $3 THEN 'accepted' ELSE 'rejected' END,
                     reviewed_by = $4, reviewed_at = CURRENT_TIMESTAMP
                 WHERE id = $1 AND to_alliance_id = $2 AND status = 'pending'
                   AND expires_at > CURRENT_TIMESTAMP
                 RETURNING proposed_status::TEXT AS kind",
                &[&proposal_id, &actor.alliance_id, &accept, &user_id],
            )
            .await?
            .ok_or(AllianceError::NotFound("Proposal"))?
            .get::<_, String>("kind");
        if !accept {
            let recipients =
                members_with_right(&transaction, from_id, AllianceRight::ManageDiplomacy).await?;
            tell(
                &transaction,
                &recipients,
                &Notice {
                    kind: "alliance_diplomacy",
                    event: "proposal_refused",
                    title: "Proposal refused",
                    message: &format!("[{}] refused your proposal.", actor.tag),
                    alliance_id: actor.alliance_id,
                },
            )
            .await?;
        } else if kind == PEACE {
            let war = open_war(&transaction, actor.alliance_id, from_id)
                .await?
                .ok_or(AllianceError::Conflict("This war is already over"))?;
            end_war(&transaction, &war, "agreement").await?;
        } else {
            let (low, high) = ordered(actor.alliance_id, from_id);
            transaction
                .execute(
                    "INSERT INTO diplomatic_relations
                        (alliance_id, target_alliance_id, status, approved_by)
                     VALUES ($1, $2, 'alliance', $3)
                     ON CONFLICT (alliance_id, target_alliance_id) DO UPDATE
                     SET status = 'alliance', approved_by = EXCLUDED.approved_by,
                         established_at = CURRENT_TIMESTAMP, terminated_at = NULL",
                    &[&low, &high, &user_id],
                )
                .await?;
            tell_both(
                &transaction,
                actor.alliance_id,
                from_id,
                "pact_started",
                "New pact",
                "Your alliances now have a pact.",
            )
            .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    /// Either side can end a pact at once.
    pub async fn end_alliance_pact(&self, user_id: i32, other_id: i32) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, Some(other_id)).await?;
        actor.require(AllianceRight::ManageDiplomacy)?;
        let (low, high) = ordered(actor.alliance_id, other_id);
        let changed = transaction
            .execute(
                "UPDATE diplomatic_relations
                 SET status = 'neutral', terminated_at = CURRENT_TIMESTAMP
                 WHERE alliance_id = $1 AND target_alliance_id = $2
                   AND status = 'alliance' AND terminated_at IS NULL",
                &[&low, &high],
            )
            .await?;
        found(changed, "Pact")?;
        tell_both(
            &transaction,
            actor.alliance_id,
            other_id,
            "pact_ended",
            "Pact ended",
            &format!("[{}] ended the pact.", actor.tag),
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn declare_alliance_war(
        &self,
        user_id: i32,
        other_id: i32,
        message: &str,
    ) -> AllianceResult<i32> {
        let message = check_text(message, DECLARATION_MAX_CHARS).map_err(AllianceError::Invalid)?;
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let actor = lock_actor(&transaction, user_id, Some(other_id)).await?;
        actor.require(AllianceRight::DeclareWar)?;
        require_shared_universe(&transaction, actor.alliance_id, other_id).await?;
        if has_pact(&transaction, actor.alliance_id, other_id).await? {
            return Err(AllianceError::Conflict(
                "End your pact before you declare war",
            ));
        }
        if open_war(&transaction, actor.alliance_id, other_id)
            .await?
            .is_some()
        {
            return Err(AllianceError::Conflict("Your alliances are already at war"));
        }
        let id = transaction
            .query_one(
                "INSERT INTO alliance_wars
                    (attacker_alliance_id, defender_alliance_id, declaration_message,
                     status, started_at, ends_at)
                 VALUES ($1, $2, $3, 'active', CURRENT_TIMESTAMP,
                         now() + $4::INTEGER * INTERVAL '1 day')
                 RETURNING id",
                &[&actor.alliance_id, &other_id, &message, &WAR_DAYS],
            )
            .await?
            .get("id");
        withdraw_proposals(&transaction, actor.alliance_id, Some(other_id)).await?;
        tell_both(
            &transaction,
            actor.alliance_id,
            other_id,
            "war_declared",
            "War",
            &format!("[{}] declared war.", actor.tag),
        )
        .await?;
        transaction.commit().await?;
        Ok(id)
    }

    /// Ends every war that is over. For the scheduler; pages and actions also do
    /// it for the alliances they touch. Returns how many it ended.
    pub async fn end_due_alliance_wars(&self) -> AllianceResult<u64> {
        let mut client = self.pool.get().await?;
        let due = client
            .query(
                "SELECT id, now() AS found_at FROM alliance_wars
                 WHERE status <> 'ended' AND ends_at <= now() ORDER BY ends_at LIMIT 500",
                &[],
            )
            .await?;
        let mut ended = 0;
        for row in &due {
            let transaction = client.transaction().await?;
            // Over is over, also if the clock has stepped back since.
            let war = transaction
                .query_opt(
                    "SELECT id, attacker_alliance_id, defender_alliance_id,
                            attacker_destroyed, defender_destroyed
                     FROM alliance_wars
                     WHERE id = $1 AND status <> 'ended'
                       AND ends_at <= GREATEST(now(), $2::TIMESTAMPTZ) FOR UPDATE",
                    &[
                        &row.get::<_, i32>("id"),
                        &row.get::<_, SystemTime>("found_at"),
                    ],
                )
                .await?;
            if let Some(war) = war {
                end_war(&transaction, &War::from_row(&war), "time").await?;
                transaction.commit().await?;
                ended += 1;
            }
        }
        Ok(ended)
    }
}

/// Counts a battle for the war between the alliances of the two players, if
/// there is one. Returns whether it counted; repeating it counts nothing.
///
/// Call it in the transaction that stores the combat report, with the units
/// that each side lost for good.
pub async fn record_alliance_war_battle(
    transaction: &Transaction<'_>,
    combat_report_id: i32,
    attacker_id: i32,
    defender_id: i32,
    attacker_lost: &[(Unit, i64)],
    defender_lost: &[(Unit, i64)],
) -> AllianceResult<bool> {
    record_war_losses(
        transaction,
        WarEvent::Battle(combat_report_id),
        attacker_id,
        defender_id,
        attacker_lost,
        defender_lost,
    )
    .await
}

/// The same for the impact of missiles, which has no combat report.
pub async fn record_alliance_war_missiles(
    transaction: &Transaction<'_>,
    missile_attack_id: i32,
    attacker_id: i32,
    defender_id: i32,
    attacker_lost: &[(Unit, i64)],
    defender_lost: &[(Unit, i64)],
) -> AllianceResult<bool> {
    record_war_losses(
        transaction,
        WarEvent::Missiles(missile_attack_id),
        attacker_id,
        defender_id,
        attacker_lost,
        defender_lost,
    )
    .await
}

/// What the losses come from. Each counts once in a war.
#[derive(Debug, Clone, Copy)]
enum WarEvent {
    Battle(i32),
    Missiles(i32),
}

async fn record_war_losses(
    transaction: &Transaction<'_>,
    event: WarEvent,
    attacker_id: i32,
    defender_id: i32,
    attacker_lost: &[(Unit, i64)],
    defender_lost: &[(Unit, i64)],
) -> AllianceResult<bool> {
    let Some(war) = transaction
        .query_opt(
            "SELECT war.id, attacker.alliance_id AS attacker_side,
                    defender.alliance_id AS defender_side,
                    war.attacker_alliance_id = attacker.alliance_id AS same_direction
             FROM alliance_wars AS war, users AS attacker, users AS defender
             WHERE attacker.id = $1 AND defender.id = $2
               AND war.status <> 'ended' AND war.ends_at > now()
               AND ((war.attacker_alliance_id = attacker.alliance_id
                     AND war.defender_alliance_id = defender.alliance_id)
                 OR (war.attacker_alliance_id = defender.alliance_id
                     AND war.defender_alliance_id = attacker.alliance_id))
             FOR UPDATE OF war",
            &[&attacker_id, &defender_id],
        )
        .await?
    else {
        return Ok(false);
    };
    let war_id = war.get::<_, i32>("id");
    let (attacker_losses, defender_losses) = (
        resource_value(attacker_lost)?,
        resource_value(defender_lost)?,
    );
    let (combat_report_id, missile_attack_id) = match event {
        WarEvent::Battle(id) => (Some(id), None),
        WarEvent::Missiles(id) => (None, Some(id)),
    };
    let inserted = transaction
        .execute(
            "INSERT INTO war_battles
                (war_id, combat_id, attacker_user_id, defender_user_id,
                 attacker_alliance_id, defender_alliance_id, attacker_losses, defender_losses,
                 missile_attack_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT DO NOTHING",
            &[
                &war_id,
                &combat_report_id,
                &attacker_id,
                &defender_id,
                &war.get::<_, i32>("attacker_side"),
                &war.get::<_, i32>("defender_side"),
                &attacker_losses,
                &defender_losses,
                &missile_attack_id,
            ],
        )
        .await?;
    if inserted == 0 {
        return Ok(false);
    }
    // Each side of the war is credited with what the other one lost.
    let (by_attacker, by_defender) = if war.get("same_direction") {
        (defender_losses, attacker_losses)
    } else {
        (attacker_losses, defender_losses)
    };
    transaction
        .execute(
            "UPDATE alliance_wars
             SET attacker_destroyed = attacker_destroyed + $2,
                 defender_destroyed = defender_destroyed + $3,
                 attacker_score = LEAST((attacker_destroyed + $2) / 1000, 2147483647)::INTEGER,
                 defender_score = LEAST((defender_destroyed + $3) / 1000, 2147483647)::INTEGER,
                 total_battles = COALESCE(total_battles, 0) + 1
             WHERE id = $1",
            &[&war_id, &by_attacker, &by_defender],
        )
        .await?;
    Ok(true)
}

fn resource_value(units: &[(Unit, i64)]) -> AllianceResult<i64> {
    let mut value = 0_i128;
    for (unit, count) in units {
        if *count < 0 {
            return Err(AllianceError::Invalid(format!(
                "negative number of destroyed units: {unit}"
            )));
        }
        let cost = unit.spec().cost;
        value += (i128::from(cost.metal) + i128::from(cost.crystal) + i128::from(cost.deuterium))
            * i128::from(*count);
    }
    // Far above any real battle, and leaves room to add up a thousand of them.
    Ok(value.min(i128::from(i64::MAX / 1_000)) as i64)
}

/// Ends the wars of a locked alliance whose time is over.
pub(super) async fn end_due_wars(
    transaction: &Transaction<'_>,
    alliance_id: i32,
) -> AllianceResult<()> {
    let due = transaction
        .query(
            "SELECT id, attacker_alliance_id, defender_alliance_id,
                    attacker_destroyed, defender_destroyed
             FROM alliance_wars
             WHERE status <> 'ended' AND ends_at <= now()
               AND (attacker_alliance_id = $1 OR defender_alliance_id = $1)
             ORDER BY id FOR UPDATE",
            &[&alliance_id],
        )
        .await?;
    for row in &due {
        end_war(transaction, &War::from_row(row), "time").await?;
    }
    Ok(())
}

/// For an alliance that ends: its wars are decided by what was destroyed so far.
pub(super) async fn end_all_relations(
    transaction: &Transaction<'_>,
    alliance_id: i32,
) -> AllianceResult<()> {
    let wars = transaction
        .query(
            "SELECT id, attacker_alliance_id, defender_alliance_id,
                    attacker_destroyed, defender_destroyed
             FROM alliance_wars
             WHERE status <> 'ended'
               AND (attacker_alliance_id = $1 OR defender_alliance_id = $1)
             ORDER BY id FOR UPDATE",
            &[&alliance_id],
        )
        .await?;
    for row in &wars {
        end_war(transaction, &War::from_row(row), "disbanded").await?;
    }
    transaction
        .execute(
            "UPDATE diplomatic_relations
             SET status = 'neutral', terminated_at = CURRENT_TIMESTAMP
             WHERE (alliance_id = $1 OR target_alliance_id = $1) AND terminated_at IS NULL",
            &[&alliance_id],
        )
        .await?;
    withdraw_proposals(transaction, alliance_id, None).await
}

/// Closes a locked war and stores who won and who took part.
async fn end_war(transaction: &Transaction<'_>, war: &War, reason: &str) -> AllianceResult<()> {
    let winner = war.winner();
    transaction
        .execute(
            "UPDATE alliance_wars
             SET status = 'ended', ended_at = CURRENT_TIMESTAMP,
                 winner_alliance_id = $2, end_reason = $3
             WHERE id = $1",
            &[&war.id, &winner, &reason],
        )
        .await?;
    // Whoever joined after the war began does not share in its result.
    transaction
        .execute(
            "INSERT INTO war_participants (war_id, user_id, alliance_id, battles_fought)
             SELECT war.id, member.user_id, member.alliance_id,
                    (SELECT COUNT(*) FROM war_battles AS battle
                     WHERE battle.war_id = war.id
                       AND member.user_id IN (battle.attacker_user_id, battle.defender_user_id)
                    )::INTEGER
             FROM alliance_wars AS war
             JOIN alliance_members AS member
               ON member.alliance_id IN (war.attacker_alliance_id, war.defender_alliance_id)
             WHERE war.id = $1 AND member.joined_at <= war.started_at
             ON CONFLICT (war_id, user_id) DO NOTHING",
            &[&war.id],
        )
        .await?;
    transaction
        .execute(
            "UPDATE diplomatic_proposals SET status = 'expired'
             WHERE status = 'pending' AND proposed_status = 'neutral'
               AND from_alliance_id IN ($1, $2) AND to_alliance_id IN ($1, $2)",
            &[&war.attacker_id, &war.defender_id],
        )
        .await?;
    for (alliance_id, other_id) in [
        (war.attacker_id, war.defender_id),
        (war.defender_id, war.attacker_id),
    ] {
        let (result, message) = match winner {
            None => ("draw", "The war ended in a draw."),
            Some(id) if id == alliance_id => ("won", "The war is over. Your alliance won."),
            Some(_) => ("lost", "The war is over. Your alliance lost."),
        };
        let members = member_ids(transaction, alliance_id).await?;
        tell_with(
            transaction,
            &members,
            &Notice {
                kind: "alliance_diplomacy",
                event: "war_ended",
                title: "End of the war",
                message,
                alliance_id: other_id,
            },
            serde_json::json!({ "result": result }),
        )
        .await?;
    }
    Ok(())
}

async fn open_war(
    transaction: &Transaction<'_>,
    alliance_a: i32,
    alliance_b: i32,
) -> AllianceResult<Option<War>> {
    Ok(transaction
        .query_opt(
            "SELECT id, attacker_alliance_id, defender_alliance_id,
                    attacker_destroyed, defender_destroyed
             FROM alliance_wars
             WHERE status <> 'ended'
               AND LEAST(attacker_alliance_id, defender_alliance_id)
                   = LEAST($1::INTEGER, $2::INTEGER)
               AND GREATEST(attacker_alliance_id, defender_alliance_id)
                   = GREATEST($1::INTEGER, $2::INTEGER)
             FOR UPDATE",
            &[&alliance_a, &alliance_b],
        )
        .await?
        .map(|row| War::from_row(&row)))
}

async fn has_pact(
    transaction: &Transaction<'_>,
    alliance_a: i32,
    alliance_b: i32,
) -> AllianceResult<bool> {
    let (low, high) = ordered(alliance_a, alliance_b);
    Ok(transaction
        .query_opt(
            "SELECT id FROM diplomatic_relations
             WHERE alliance_id = $1 AND target_alliance_id = $2
               AND status = 'alliance' AND terminated_at IS NULL",
            &[&low, &high],
        )
        .await?
        .is_some())
}

async fn withdraw_proposals(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    other_id: Option<i32>,
) -> AllianceResult<()> {
    transaction
        .execute(
            "UPDATE diplomatic_proposals SET status = 'expired'
             WHERE status = 'pending' AND $1 IN (from_alliance_id, to_alliance_id)
               AND ($2::INTEGER IS NULL OR $2 IN (from_alliance_id, to_alliance_id))",
            &[&alliance_id, &other_id],
        )
        .await?;
    Ok(())
}

async fn require_shared_universe(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    other_id: i32,
) -> AllianceResult<()> {
    transaction
        .query_opt(
            "SELECT other.id FROM alliances AS mine
             JOIN users AS my_founder ON my_founder.id = mine.founder_id
             JOIN alliances AS other ON other.id = $2
             JOIN users AS other_founder ON other_founder.id = other.founder_id
             WHERE mine.id = $1 AND my_founder.universe_id = other_founder.universe_id",
            &[&alliance_id, &other_id],
        )
        .await?
        .map(|_| ())
        .ok_or(AllianceError::NotFound("Alliance"))
}

async fn tell_both(
    transaction: &Transaction<'_>,
    alliance_id: i32,
    other_id: i32,
    event: &'static str,
    title: &str,
    message: &str,
) -> AllianceResult<()> {
    // Each side is pointed to the other.
    for (reader, subject) in [(alliance_id, other_id), (other_id, alliance_id)] {
        let members = member_ids(transaction, reader).await?;
        tell(
            transaction,
            &members,
            &Notice {
                kind: "alliance_diplomacy",
                event,
                title,
                message,
                alliance_id: subject,
            },
        )
        .await?;
    }
    Ok(())
}

fn ordered(a: i32, b: i32) -> (i32, i32) {
    (a.min(b), a.max(b))
}
