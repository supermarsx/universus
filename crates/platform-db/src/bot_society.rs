//! Bot decisions may use public alliance rules and the bot's own action history.
//! All changes go through the ordinary alliance methods.
use crate::{AllianceError, BotTurn, Database, DbResult};
use deadpool_postgres::Object;
use serde_json::Value;
use tokio_postgres::types::Json;

pub struct Rules {
    pub cost: i64,
    pub capacity: i64,
    pub recent: Vec<String>,
}

impl Database {
    pub async fn bot_society_rules(&self, turn: &BotTurn) -> DbResult<Option<Rules>> {
        let client = self.pool.get().await.map_err(text)?;
        let row = client.query_opt(
            "SELECT COALESCE(active_event_rules(w.id) ->> cost.parameter_key,w.game_settings ->> cost.parameter_key, cost.current_value)::BIGINT AS cost,
                    COALESCE(active_event_rules(w.id) ->> cap.parameter_key,w.game_settings ->> cap.parameter_key, cap.current_value)::BIGINT AS capacity,
                    ARRAY(SELECT action_key FROM bot_turns
                          WHERE user_id = u.id AND kind IN ('alliance_create','alliance_apply',
                                'alliance_join','alliance_accept')
                            AND created_at >= now() - INTERVAL '7 days') AS recent
             FROM users u JOIN universes w ON w.id = u.universe_id
             JOIN config_parameters cost ON cost.parameter_key = 'alliance.creation_cost'
             JOIN config_parameters cap ON cap.parameter_key = 'alliance.max_members'
             WHERE u.id = $1 AND w.id = $2 AND u.is_bot
               AND (bot_society_enabled(u.id, 'alliance_create') OR bot_society_enabled(u.id, 'alliance_join'))
               AND NOT EXISTS (SELECT 1 FROM bot_turns WHERE user_id = u.id
                    AND kind IN ('alliance_create','alliance_apply','alliance_join','alliance_accept')
                    AND created_at > now() - INTERVAL '30 minutes')",
            &[&turn.user_id, &turn.universe_id],
        ).await.map_err(text)?;
        Ok(row.map(|row| Rules {
            cost: row.get("cost"),
            capacity: row.get("capacity"),
            recent: row.get("recent"),
        }))
    }

    /// Hand off leadership before leaving. If the remaining members are all
    /// banned, ordinary erasure's release_departed_member handles succession.
    pub(crate) async fn retire_bot_society(&self, user: i32) -> DbResult<()> {
        for item in self.own_alliance_applications(user).await.map_err(text)? {
            match self.withdraw_alliance_application(user, item.id).await {
                Ok(()) | Err(AllianceError::NotFound(_)) => {}
                Err(error) => return Err(text(error)),
            }
        }
        let home = match self.alliance_home(user).await {
            Ok(home) => home,
            Err(AllianceError::NotMember | AllianceError::NotFound(_)) => return Ok(()),
            Err(error) => return Err(text(error)),
        };
        if home.profile.founder_id == user && home.profile.member_count > 1 {
            let roster = self
                .alliance_roster(user, home.profile.id)
                .await
                .map_err(text)?;
            let mut transferred = false;
            for member in roster.iter().filter(|member| member.user_id != user) {
                match self.transfer_alliance(user, member.user_id).await {
                    Ok(()) => {
                        transferred = true;
                        break;
                    }
                    Err(AllianceError::Conflict(_) | AllianceError::NotFound(_)) => continue,
                    Err(error) => return Err(text(error)),
                }
            }
            if !transferred {
                return Ok(());
            }
        }
        match self.leave_alliance(user).await {
            Ok(()) | Err(AllianceError::NotMember) => Ok(()),
            Err(error) => Err(text(error)),
        }
    }
}

/// A crashed worker never reissues a social action. Check its actual receipt
/// against the original plan, excluding applications left by previous turns.
pub(crate) async fn recover(
    connection: &Object,
    user_id: i32,
    kind: &str,
    action: &Value,
) -> DbResult<bool> {
    connection.query_one(
        "SELECT EXISTS (
            SELECT 1 FROM bot_turns p
            WHERE p.user_id = $1 AND p.kind = $2 AND p.action = $3 AND p.state = 'planned'
              AND CASE p.kind
              WHEN 'alliance_create' THEN EXISTS (
                  SELECT 1 FROM alliances WHERE founder_id = p.user_id AND tag = p.action->>'tag'
                      AND name = p.action->>'name' AND created_at >= p.created_at)
              WHEN 'alliance_apply' THEN EXISTS (
                  SELECT 1 FROM alliance_applications WHERE user_id = p.user_id
                      AND alliance_id::TEXT = p.action->>'allianceId' AND created_at >= p.created_at)
              WHEN 'alliance_accept' THEN EXISTS (
                  SELECT 1 FROM alliance_applications WHERE reviewed_by = p.user_id
                      AND id::TEXT = p.action->>'applicationId' AND status = 'accepted')
              WHEN 'alliance_join' THEN EXISTS (
                  SELECT 1 FROM alliance_invitations WHERE user_id = p.user_id
                      AND id::TEXT = p.action->>'invitationId' AND status = 'accepted')
              ELSE FALSE END)",
        &[&user_id, &kind, &Json(action)],
    ).await.map(|row| row.get(0)).map_err(text)
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
