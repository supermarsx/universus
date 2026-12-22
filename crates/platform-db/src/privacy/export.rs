//! Subject-access export.

use tokio_postgres::types::{Json, ToSql};

use super::jobs::{
    lock_request_and_job, mark_job_delivered, set_actor, validate_job_lease,
    validate_request_for_job,
};
use super::types::{database_error, PreparedExportArtifact, PrivacyError};
use crate::Database;

/// Subject-access export inventory. Every category is read from the durable
/// PostgreSQL source of truth when that table exists. Credential material is
/// intentionally excluded: password hashes, session/reset/verification
/// tokens, TOTP secrets, backup codes, encrypted request payloads, export
/// token digests, and worker lease internals never enter an export. Neither do
/// battle seeds, staff notes and facts about other players in shared reports.
pub const PRIVACY_EXPORT_DATA_INVENTORY: &[&str] = &[
    "profile",
    "planets_resources_buildings_and_inventory",
    "research",
    "construction_research_and_shipyard_queues",
    "fleets",
    "combat_and_espionage_reports",
    "messages_private_and_alliance_chat",
    "alliance_membership_and_authored_content",
    "scores_achievements_badges_and_rewards",
    "notifications_blocks_and_restrictions",
    "purchases_and_enhanced_purchases",
    "security_admin_and_activity_history",
    "account_security_metadata",
    "privacy_requests_decisions_consents_and_preferences",
];

impl Database {
    pub async fn privacy_export_snapshot(
        &self,
        universe_id: i64,
        user_id: i32,
    ) -> Result<serde_json::Value, PrivacyError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let profile = client
            .query_opt(
                "SELECT jsonb_build_object(
                    'id', id,
                    'universeId', universe_id,
                    'username', username,
                    'email', email,
                    'createdAt', created_at,
                    'lastLogin', last_login,
                    'accountStatus', account_status,
                    'emailVerified', email_verified,
                    'allianceId', alliance_id,
                    'privacyRestricted', privacy_restriction_active,
                    'erasurePending', privacy_erasure_pending
                 ) AS profile
                 FROM users
                 WHERE universe_id = $1 AND id = $2",
                &[&universe_id, &user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(PrivacyError::NotFound)?;
        let generated_at = client
            .query_one("SELECT EXTRACT(EPOCH FROM clock_timestamp())::BIGINT", &[])
            .await
            .map_err(database_error)?
            .get::<_, i64>(0);

        let mut export = serde_json::Map::new();
        export.insert("schemaVersion".to_string(), serde_json::json!(1));
        export.insert(
            "generatedAtUnix".to_string(),
            serde_json::json!(generated_at),
        );
        export.insert(
            "inventory".to_string(),
            serde_json::json!(PRIVACY_EXPORT_DATA_INVENTORY),
        );
        export.insert(
            "profile".to_string(),
            profile.get::<_, Json<serde_json::Value>>("profile").0,
        );

        let sources: &[(&str, &str, &str)] = &[
            (
                "planets",
                "planets",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT planets.* FROM planets
                       WHERE universe_id = $1 AND user_id = $2) AS row_data",
            ),
            (
                "research",
                "research",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data)), '[]'::jsonb) AS data
                 FROM (SELECT research.* FROM research
                       JOIN users ON users.id = research.user_id
                       WHERE users.universe_id = $1 AND research.user_id = $2) AS row_data",
            ),
            (
                "constructionQueue",
                "construction_queue",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT queue.* FROM construction_queue AS queue
                       JOIN planets ON planets.id = queue.planet_id
                       WHERE planets.universe_id = $1 AND planets.user_id = $2) AS row_data",
            ),
            (
                "researchQueue",
                "research_queue",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT queue.* FROM research_queue AS queue
                       JOIN users ON users.id = queue.user_id
                       WHERE users.universe_id = $1 AND queue.user_id = $2) AS row_data",
            ),
            (
                "shipyardQueue",
                "shipyard_queue",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT queue.* FROM shipyard_queue AS queue
                       JOIN planets ON planets.id = queue.planet_id
                       WHERE planets.universe_id = $1 AND planets.user_id = $2) AS row_data",
            ),
            (
                "fleets",
                "fleets",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT fleets.* FROM fleets
                       JOIN users ON users.id = fleets.user_id
                       WHERE users.universe_id = $1 AND fleets.user_id = $2) AS row_data",
            ),
            // The player's own side and the shared outcome. The opponent's name,
            // forces, losses and technology are left out, and so are the rounds,
            // which mix both sides.
            (
                "combatReports",
                "combat_reports",
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT report.id, jsonb_build_object(
                              'id', report.id,
                              'role', own.side,
                              'winner', report.winner,
                              'fought_at', COALESCE(to_jsonb(report) -> 'fought_at',
                                                    to_jsonb(report.battle_time)),
                              'target_kind', report.target_kind,
                              'galaxy', report.planet_galaxy,
                              'system', report.planet_system,
                              'position', report.planet_position,
                              'forces', to_jsonb(report) -> (own.side || '_forces'),
                              'losses', to_jsonb(report) -> (own.side || '_losses'),
                              'technology', to_jsonb(report) -> (own.side || '_technology'),
                              'loot_metal', report.loot_metal,
                              'loot_crystal', report.loot_crystal,
                              'loot_deuterium', report.loot_deuterium,
                              'debris_metal', report.debris_metal,
                              'debris_crystal', report.debris_crystal) AS data
                       FROM combat_reports AS report
                       CROSS JOIN LATERAL (
                           SELECT CASE WHEN report.attacker_id = $2
                                       THEN 'attacker' ELSE 'defender' END AS side) AS own
                       WHERE report.universe_id = $1
                         AND (report.attacker_id = $2 OR report.defender_id = $2)) AS row_data",
            ),
            // The player's own fleets in battles, also those led by others. Nothing
            // of the other players, not even that they took part.
            (
                "battleParticipations",
                "combat_report_participants",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data)
                                           ORDER BY row_data.report_id, row_data.side,
                                                    row_data.slot), '[]'::jsonb) AS data
                 FROM (SELECT part.report_id, part.side, part.slot, part.fleet_id,
                              report.winner, report.fought_at, report.target_kind,
                              report.planet_galaxy AS galaxy, report.planet_system AS system,
                              report.planet_position AS position,
                              part.technology, part.forces, part.losses, part.rebuilt,
                              part.cargo_capacity, part.cargo_kept, part.loot_metal,
                              part.loot_crystal, part.loot_deuterium
                       FROM combat_report_participants AS part
                       JOIN combat_reports AS report ON report.id = part.report_id
                       WHERE report.universe_id = $1 AND part.user_id = $2) AS row_data",
            ),
            // Whom the player invited is the other's data.
            (
                "jointAttackInvitations",
                "acs_invitations",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT invitation.id, invitation.group_id, invitation.status,
                              CASE WHEN invitation.user_id = $2 THEN 'received' ELSE 'sent' END
                                  AS direction,
                              invitation.created_at, invitation.answered_at
                       FROM acs_invitations AS invitation
                       JOIN acs_groups AS acs ON acs.id = invitation.group_id
                       WHERE acs.universe_id = $1
                         AND $2 IN (invitation.user_id, invitation.invited_by)) AS row_data",
            ),
            (
                "depotSupplies",
                "alliance_depot_supplies",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT supply.id,
                              CASE WHEN supply.host_user_id = $2 THEN 'given' ELSE 'received' END
                                  AS direction,
                              supply.deuterium, supply.hold_seconds, supply.supplied_at
                       FROM alliance_depot_supplies AS supply
                       JOIN fleets AS fleet ON fleet.id = supply.fleet_id
                       WHERE fleet.universe_id = $1
                         AND $2 IN (supply.host_user_id, supply.guest_user_id)) AS row_data",
            ),
            // Only the player's own missions, without what they revealed about the
            // target. A target is not told of the report, as in the game.
            (
                "espionageReports",
                "espionage_reports",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT report.id, report.created_at, report.target_kind,
                              report.target_galaxy, report.target_system,
                              report.target_position, report.detail_level,
                              report.probes_sent
                       FROM espionage_reports AS report
                       WHERE report.universe_id = $1 AND report.spy_id = $2) AS row_data",
            ),
            (
                "messages",
                "messages",
                // Without what the other side did with the message: read or deleted it.
                // A circular is one row for each member; only the player's own copy.
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT message.id,
                              CASE WHEN message.to_user_id = $2
                                   THEN to_jsonb(message) - ARRAY['sender_deleted_at', 'command_id']
                                   ELSE to_jsonb(message) - ARRAY['recipient_deleted_at', 'is_read']
                              END AS data
                       FROM messages AS message
                       WHERE (message.to_user_id = $2
                              OR (message.from_user_id = $2
                                  AND message.message_type <> 'alliance_circular'))
                         AND EXISTS (SELECT 1 FROM users
                                     WHERE universe_id = $1 AND id = $2)) AS row_data",
            ),
            (
                "privateConversations",
                "private_conversations",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT conversations.* FROM private_conversations AS conversations
                       WHERE (conversations.user1_id = $2 OR conversations.user2_id = $2)
                         AND EXISTS (SELECT 1 FROM users
                                     WHERE universe_id = $1 AND id = $2)) AS row_data",
            ),
            (
                "privateMessages",
                "private_messages",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT private_messages.* FROM private_messages
                       JOIN private_conversations AS conversations
                         ON conversations.id = private_messages.conversation_id
                       WHERE (conversations.user1_id = $2 OR conversations.user2_id = $2)
                         AND EXISTS (SELECT 1 FROM users
                                     WHERE universe_id = $1 AND id = $2)) AS row_data",
            ),
            (
                "chatMessages",
                "chat_messages",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT chat_messages.* FROM chat_messages
                       JOIN users ON users.id = chat_messages.user_id
                       WHERE users.universe_id = $1 AND chat_messages.user_id = $2) AS row_data",
            ),
            (
                "allianceChat",
                "alliance_chat",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT chat.* FROM alliance_chat AS chat
                       JOIN users ON users.id = chat.user_id
                       WHERE users.universe_id = $1 AND chat.user_id = $2) AS row_data",
            ),
            (
                "allianceMessages",
                "alliance_messages",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT messages.* FROM alliance_messages AS messages
                       JOIN users ON users.id = messages.sender_id
                       WHERE users.universe_id = $1 AND messages.sender_id = $2) AS row_data",
            ),
            (
                "allianceMemberships",
                "alliance_members",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data)), '[]'::jsonb) AS data
                 FROM (SELECT members.*, to_jsonb(alliances)
                                      - ARRAY['admin_notes', 'auto_application_notes'] AS alliance
                       FROM alliance_members AS members
                       JOIN alliances ON alliances.id = members.alliance_id
                       JOIN users ON users.id = members.user_id
                       WHERE users.universe_id = $1 AND members.user_id = $2) AS row_data",
            ),
            (
                "scores",
                "player_scores",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data)), '[]'::jsonb) AS data
                 FROM (SELECT scores.* FROM player_scores AS scores
                       JOIN users ON users.id = scores.user_id
                       WHERE users.universe_id = $1 AND scores.user_id = $2) AS row_data",
            ),
            (
                "achievements",
                "user_achievements",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data)), '[]'::jsonb) AS data
                 FROM (SELECT achievements.* FROM user_achievements AS achievements
                       JOIN users ON users.id = achievements.user_id
                       WHERE users.universe_id = $1 AND achievements.user_id = $2) AS row_data",
            ),
            (
                "badges",
                "user_badges",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data)), '[]'::jsonb) AS data
                 FROM (SELECT user_badges.user_id, user_badges.badge_id,
                              user_badges.earned_at, badges.code, badges.name,
                              badges.description, badges.icon_url
                       FROM user_badges
                       JOIN badges ON badges.id = user_badges.badge_id
                       JOIN users ON users.id = user_badges.user_id
                       WHERE users.universe_id = $1 AND user_badges.user_id = $2) AS row_data",
            ),
            (
                "rewards",
                "user_rewards",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data)), '[]'::jsonb) AS data
                 FROM (SELECT user_rewards.user_id, user_rewards.reward_id,
                              user_rewards.granted_at, rewards.code, rewards.name,
                              rewards.description, rewards.reward_type, rewards.value
                       FROM user_rewards
                       JOIN rewards ON rewards.id = user_rewards.reward_id
                       JOIN users ON users.id = user_rewards.user_id
                       WHERE users.universe_id = $1 AND user_rewards.user_id = $2) AS row_data",
            ),
            (
                "notifications",
                "notifications",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT notifications.* FROM notifications
                       JOIN users ON users.id = notifications.user_id
                       WHERE users.universe_id = $1 AND notifications.user_id = $2) AS row_data",
            ),
            (
                "blocks",
                "player_blocks",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT blocks.* FROM player_blocks AS blocks
                       WHERE blocks.user_id = $2
                         AND EXISTS (SELECT 1 FROM users
                                     WHERE universe_id = $1 AND id = $2)) AS row_data",
            ),
            (
                "chatRestrictions",
                "chat_restrictions",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT restrictions.id, restrictions.user_id,
                              restrictions.channel_id, restrictions.restriction_type,
                              restrictions.reason, restrictions.restricted_by,
                              restrictions.expires_at, restrictions.created_at
                       FROM chat_restrictions AS restrictions
                       JOIN users ON users.id = restrictions.user_id
                       WHERE users.universe_id = $1 AND restrictions.user_id = $2) AS row_data",
            ),
            (
                "accountBlocks",
                "user_blocks",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT blocks.id, blocks.user_id, blocks.block_type,
                              blocks.reason, blocks.duration_minutes, blocks.start_time,
                              blocks.end_time, blocks.is_permanent, blocks.is_active,
                              blocks.blocked_by, blocks.unblocked_by, blocks.unblock_time,
                              blocks.unblock_reason, blocks.appeal_status,
                              blocks.severity_level
                       FROM user_blocks AS blocks
                       JOIN users ON users.id = blocks.user_id
                       WHERE users.universe_id = $1 AND blocks.user_id = $2) AS row_data",
            ),
            (
                "purchases",
                "purchases",
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT purchases.id,
                              to_jsonb(purchases) - ARRAY['stripe_payment_intent_id'] AS data
                       FROM purchases
                       JOIN users ON users.id = purchases.user_id
                       WHERE users.universe_id = $1 AND purchases.user_id = $2) AS row_data",
            ),
            (
                "enhancedPurchases",
                "shop_purchases_enhanced",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT purchases.id, purchases.user_id, purchases.item_type,
                              purchases.item_id, purchases.quantity, purchases.price_usd,
                              purchases.currency, purchases.payment_method,
                              purchases.promotion_id, purchases.discount_applied,
                              purchases.final_price, purchases.status, purchases.ip_address,
                              purchases.user_agent, purchases.device_type, purchases.referrer,
                              purchases.created_at, purchases.completed_at, purchases.refunded_at
                       FROM shop_purchases_enhanced AS purchases
                       JOIN users ON users.id = purchases.user_id
                       WHERE users.universe_id = $1 AND purchases.user_id = $2) AS row_data",
            ),
            (
                "securityAudit",
                "security_audit_logs",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT audit.id, audit.user_id, audit.event_type,
                              audit.event_description, audit.severity, audit.ip_address,
                              audit.user_agent, audit.created_at
                       FROM security_audit_logs AS audit
                       JOIN users ON users.id = audit.user_id
                       WHERE users.universe_id = $1 AND audit.user_id = $2) AS row_data",
            ),
            (
                "activityHistory",
                "user_activity_logs",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT activity.id, activity.user_id, activity.activity_type,
                              activity.description, activity.ip_address, activity.created_at
                       FROM user_activity_logs AS activity
                       JOIN users ON users.id = activity.user_id
                       WHERE users.universe_id = $1 AND activity.user_id = $2) AS row_data",
            ),
            (
                "adminAudit",
                "admin_audit_logs",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT audit.id, audit.admin_id, audit.admin_username,
                              audit.action_type, audit.action_category, audit.target_type,
                              audit.target_id, audit.target_identifier, audit.timestamp,
                              audit.severity, audit.success, audit.error_message,
                              audit.action, audit.resource_type, audit.created_at
                       FROM admin_audit_logs AS audit
                       WHERE (audit.admin_id = $2
                              OR (audit.target_id = $2 AND LOWER(COALESCE(audit.target_type, ''))
                                  IN ('user', 'users', 'account', 'user_account',
                                      'user-account', 'user account', 'account_user')))
                         AND EXISTS (SELECT 1 FROM users
                                     WHERE universe_id = $1 AND id = $2)) AS row_data",
            ),
            (
                "suspensions",
                "account_suspensions",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT suspensions.id, suspensions.user_id, suspensions.reason,
                              suspensions.suspended_at, suspensions.expires_at,
                              suspensions.lifted_at, suspensions.is_active,
                              suspensions.created_at, suspensions.updated_at
                       FROM account_suspensions AS suspensions
                       JOIN users ON users.id = suspensions.user_id
                       WHERE users.universe_id = $1 AND suspensions.user_id = $2) AS row_data",
            ),
            (
                "accountTransfers",
                "account_transfers",
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT transfers.id,
                              to_jsonb(transfers) - ARRAY['verification_token'] AS data
                       FROM account_transfers AS transfers
                       JOIN users ON users.id = transfers.user_id
                       WHERE users.universe_id = $1 AND transfers.user_id = $2) AS row_data",
            ),
            (
                "emailVerifications",
                "email_verifications",
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT verifications.id,
                              to_jsonb(verifications) - ARRAY['verification_token'] AS data
                       FROM email_verifications AS verifications
                       JOIN users ON users.id = verifications.user_id
                       WHERE users.universe_id = $1 AND verifications.user_id = $2) AS row_data",
            ),
            (
                "passwordResetHistory",
                "password_resets",
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT resets.id,
                              to_jsonb(resets) - ARRAY['reset_token'] AS data
                       FROM password_resets AS resets
                       JOIN users ON users.id = resets.user_id
                       WHERE users.universe_id = $1 AND resets.user_id = $2) AS row_data",
            ),
            (
                "twoFactorMetadata",
                "two_factor_auth",
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT factors.id,
                              to_jsonb(factors) - ARRAY['secret', 'backup_codes'] AS data
                       FROM two_factor_auth AS factors
                       JOIN users ON users.id = factors.user_id
                       WHERE users.universe_id = $1 AND factors.user_id = $2) AS row_data",
            ),
            (
                "sessions",
                "user_sessions",
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT sessions.id,
                              to_jsonb(sessions) - ARRAY['session_token'] AS data
                       FROM user_sessions AS sessions
                       JOIN users ON users.id = sessions.user_id
                       WHERE users.universe_id = $1 AND sessions.user_id = $2) AS row_data",
            ),
            (
                "privacyRequests",
                "gdpr_requests",
                "SELECT COALESCE(jsonb_agg(row_data.data ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT requests.id,
                              to_jsonb(requests) - ARRAY[
                                'requester_ip_digest', 'request_payload_ciphertext',
                                'payload_key_id', 'payload_nonce', 'payload_sha256'
                              ] AS data
                       FROM gdpr_requests AS requests
                       WHERE requests.universe_id = $1 AND requests.user_id = $2) AS row_data",
            ),
            (
                "privacyRequestEvents",
                "privacy_request_events",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT events.* FROM privacy_request_events AS events
                       WHERE events.universe_id = $1 AND events.user_id = $2) AS row_data",
            ),
            (
                "privacyAdminDecisions",
                "privacy_admin_decisions",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT decisions.* FROM privacy_admin_decisions AS decisions
                       WHERE decisions.universe_id = $1 AND decisions.user_id = $2) AS row_data",
            ),
            (
                "privacyRestrictionEvents",
                "privacy_restriction_events",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data) ORDER BY row_data.id), '[]'::jsonb) AS data
                 FROM (SELECT events.* FROM privacy_restriction_events AS events
                       WHERE events.universe_id = $1 AND events.user_id = $2) AS row_data",
            ),
            (
                "consents",
                "privacy_consents",
                "SELECT COALESCE(jsonb_agg(row_data.data), '[]'::jsonb) AS data
                 FROM (SELECT to_jsonb(consents) - ARRAY['proof_digest'] AS data
                       FROM privacy_consents AS consents
                       WHERE consents.universe_id = $1 AND consents.user_id = $2) AS row_data",
            ),
            (
                "communicationPreferences",
                "privacy_communication_preferences",
                "SELECT COALESCE(jsonb_agg(to_jsonb(row_data)), '[]'::jsonb) AS data
                 FROM (SELECT preferences.*
                       FROM privacy_communication_preferences AS preferences
                       WHERE preferences.universe_id = $1 AND preferences.user_id = $2) AS row_data",
            ),
        ];
        let params: &[&(dyn ToSql + Sync)] = &[&universe_id, &user_id];
        for (key, table, query) in sources {
            let value = export_array_if_table(&client, table, query, params).await?;
            export.insert((*key).to_string(), value);
        }
        Ok(serde_json::Value::Object(export))
    }

    pub async fn complete_privacy_export_job(
        &self,
        job_id: i64,
        worker_id: &str,
        artifact: PreparedExportArtifact,
    ) -> Result<bool, PrivacyError> {
        validate_export_artifact(&artifact)?;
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
        transaction
            .execute(
                "INSERT INTO privacy_export_artifacts (
                    request_id, universe_id, user_id, ciphertext, encryption_key_id,
                    encryption_nonce, plaintext_sha256, plaintext_size, expires_at
                 ) VALUES (
                    $1, $2, $3, $4, $5, $6, $7, $8,
                    now() + ($9::BIGINT * interval '1 second')
                 )
                 ON CONFLICT (request_id) DO NOTHING",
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
                ],
            )
            .await
            .map_err(database_error)?;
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

async fn export_array_if_table(
    client: &tokio_postgres::Client,
    table: &str,
    query: &str,
    params: &[&(dyn ToSql + Sync)],
) -> Result<serde_json::Value, PrivacyError> {
    let relation = format!("public.{table}");
    let exists = client
        .query_one("SELECT to_regclass($1) IS NOT NULL", &[&relation])
        .await
        .map_err(database_error)?
        .get::<_, bool>(0);
    if !exists {
        return Ok(serde_json::json!([]));
    }
    let row = client
        .query_one(query, params)
        .await
        .map_err(database_error)?;
    let mut value = row.get::<_, Json<serde_json::Value>>("data").0;
    scrub_forbidden_export_fields(&mut value);
    Ok(value)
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
