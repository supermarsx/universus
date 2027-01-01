// The entries, included by inventory.rs. Order matters twice: an erasure and the
// daily deletion go from top to bottom.

pub const DATA_INVENTORY: &[DataTable] = &[
    // --- Sign-in and security -------------------------------------------------
    table("auth_refresh_tokens", "Keeps a session alive.")
        .personal(&["token_digest"])
        .held("SELECT user_id FROM auth_sessions WHERE session_id = row_of.session_id")
        .not_exported("Digests of keys. The export would hand them to whoever reads it.")
        .erase(&[Erase::With("auth_sessions")])
        .keep_with("auth_sessions")
        .codes(&["session_id", "parent_token_digest", "replaced_by_digest"]),
    table("staff_sessions", "Sessions with step-up for the admin site.")
        .people(&["user_id"])
        .rows("staffSessions", MINE, &["session_id"])
        .erase(&[Erase::Delete(MINE)])
        .keep_with("auth_sessions")
        .codes(&["session_id"]),
    table("auth_sessions", "Where the player is signed in.")
        .people(&["user_id", "season_owner_id"])
        .personal(&["device_label", "ip_digest", "user_agent_digest", "client_network"])
        .rows("authSessions", MINE, &["session_id", "family_id", "ip_digest", "user_agent_digest", "season_owner_id", "season_owner_epoch", "season_root_sid"])
        .erase(&[Erase::Delete("user_id = $1 OR season_owner_id = $1")])
        .months(Category::Security, "expires_at")
        .codes(&["session_id", "family_id", "revoke_reason", "season_owner_epoch", "season_root_sid"]),
    table("auth_action_tokens", "Single-use links for password login, confirming an address or a new password.")
        .people(&["user_id"])
        .personal(&["target_email", "token_digest", "staff_binding"])
        .rows("confirmationLinks", MINE, &["token_digest", "event_id", "staff_binding"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "expires_at")
        .codes(&["event_id", "purpose"]),
    table("auth_external_identities", "Sign-in with another provider.")
        .people(&["user_id"])
        .personal(&["subject"])
        .rows("externalIdentities", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["issuer", "provider"]),
    table("auth_passkey_challenges", "An unfinished passkey check or registration.")
        .people(&["user_id"])
        .personal(&["challenge_id", "state"])
        .not_exported("Short-lived authentication state may contain session identifiers.")
        .erase(&[Erase::Delete(MINE)])
        .sooner("Checks expire after five minutes. New checks delete expired records.")
        .codes(&["kind"]),
    table("auth_passkeys", "Passkeys for two-step sign-in.")
        .people(&["user_id"])
        .personal(&["credential_id", "credential", "name"])
        .rows("passkeys", MINE, &["credential_id", "credential"])
        .erase(&[Erase::Delete(MINE)])
        .account(),
    table("auth_recovery_codes", "Codes for signing in without the second factor.")
        .people(&["user_id"])
        .personal(&["code_digest"])
        .rows("recoveryCodes", MINE, &["code_digest"])
        .erase(&[Erase::Delete(MINE)])
        .account(),
    table("staff_activation_codes", "First sign-in of a new member of staff.")
        .people(&["user_id"])
        .staff(&["issued_by"])
        .personal(&["code_digest"])
        .rows("staffActivationCodes", MINE, &["code_digest", "issued_by"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "expires_at"),
    table("staff_factor_approvals", "That another admin accepted the second factor.")
        .people(&["user_id"])
        .rows("staffFactorApprovals", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account(),
    table("auth_second_factors", "The second factor, encrypted.")
        .people(&["user_id"])
        .personal(&["secret_ciphertext"])
        .rows("secondFactor", MINE, &["secret_key_id", "secret_nonce", "secret_ciphertext", "last_used_step"])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["secret_key_id", "secret_nonce"]),
    table("account_terms_acceptances", "Which terms and minimum age were accepted, and when.")
        .people(&["user_id"])
        .rows("termsAcceptances", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["terms_version"]),
    table("auth_oauth_flows", "A sign-in with another provider that is under way.")
        .people(&["account_number"])
        .personal(&["subject", "email", "suggested_name", "provider_groups", "session_id"])
        .not_exported("It exists for ten minutes while you sign in.")
        .erase(&[Erase::Delete(
            "account_number = $1 OR lower(email) = (SELECT lower(email) FROM users WHERE id = $1)",
        )])
        .sooner("Each sign-in deletes those that have ended.")
        .codes(&["state_digest", "browser_digest", "provider", "intent", "return_path", "issuer"]),
    table("auth_identity_claims", "Keeps two sign-ins from making the same account.")
        .personal(&["identity_digest"])
        .not_exported("A digest that lasts for minutes.")
        .erase(&[Erase::Kept("A digest without an account that lasts for minutes.")])
        .sooner("Each sign-in deletes those that have ended.")
        .codes(&["token"]),
    table("auth_login_throttles", "Slows down guessing of passwords.")
        .personal(&["subject_digest"])
        .not_exported("A digest that belongs to an address, not to an account.")
        .erase(&[Erase::Kept("A digest without an account that lasts for hours.")])
        .sooner("Each sign-in deletes those that have ended.")
        .codes(&["scope"]),
    table("auth_used_challenges", "Keeps a solved puzzle from being used twice.")
        .codes(&["challenge_digest"]),
    table("security_audit_logs", "Security events of an account.")
        .people(&["user_id"])
        .personal(&["event_description", "ip_address", "user_agent", "metadata"])
        .rows("securityAudit", MINE, &["metadata"])
        .erase(&[Erase::Change(
            "user_id = NULL, ip_address = NULL, user_agent = NULL, metadata = NULL,
             event_description = 'privacy_erased_subject_event'",
            MINE,
        )])
        .months(Category::Security, "created_at")
        .codes(&["event_type", "severity"]),
    // --- Records of sign-ins of older versions ---------------------------------
    table("backup_verification_codes", NOT_IN_USE)
        .personal(&["verification_code"])
        .held("SELECT user_id FROM account_data_backups WHERE id = row_of.backup_id")
        .not_exported("Codes. The export would hand them to whoever reads it.")
        .erase(&[Erase::With("account_data_backups")])
        .keep_with("account_data_backups"),
    table("account_data_backups", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["backup_data"])
        .rows("accountBackups", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at"),
    table("account_transfers", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["from_email", "to_email", "verification_token", "ip_address", "user_agent"])
        .rows("accountTransfers", MINE, &["verification_token"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at")
        .codes(&["status"]),
    table("email_verifications", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["email", "verification_token", "ip_address", "user_agent"])
        .rows("emailVerifications", MINE, &["verification_token"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at")
        .codes(&["status"]),
    table("sms_verifications", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["phone_number", "verification_code", "ip_address", "user_agent"])
        .rows("smsVerifications", MINE, &["verification_code"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at")
        .codes(&["channel", "status"]),
    table("password_resets", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["reset_token", "ip_address", "user_agent"])
        .rows("passwordResetHistory", MINE, &["reset_token"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at")
        .codes(&["status"]),
    table("two_factor_auth", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["secret", "backup_codes", "recovery_email"])
        .rows("twoFactorMetadata", MINE, &["secret", "backup_codes"])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["method"]),
    table("user_sessions", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&[
            "session_token", "device_fingerprint", "device_name", "browser", "os",
            "ip_address", "location", "latitude", "longitude",
        ])
        .rows("sessions", MINE, &["session_token"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at")
        .codes(&["device_type", "status"]),
    table("user_activity_logs", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["description", "ip_address", "metadata"])
        .rows("activityHistory", MINE, &["metadata"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at")
        .codes(&["activity_type"]),
    table("player_activity_log", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["activity_data"])
        .rows("playerActivity", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at")
        .codes(&["activity_type"]),
    table("player_status", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["status_message", "session_id", "socket_id"])
        .rows("onlineStatus", MINE, &["session_id", "socket_id"])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["status", "last_action"]),
    // --- Email, SMS and consent ------------------------------------------------
    table("communication_phone_verifications", "Codes for confirming a phone number.")
        .people(&["user_id"])
        .personal(&["phone_number", "phone_hmac"])
        .rows("phoneVerifications", MINE, &["event_id", "phone_hmac"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "expires_at")
        .codes(&["event_id"]),
    table("communication_sms_spend", "What each SMS cost.")
        .people(&["user_id"])
        .rows("smsCosts", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Delivery, "spent_at"),
    table("communication_outbox_events", "How each delivery went.")
        .personal(&["actor_subject_hmac"])
        .held("SELECT user_id FROM communication_outbox WHERE id = row_of.outbox_id")
        .query(
            "deliveryHistory",
            "SELECT jsonb_build_object('delivery', event.outbox_id, 'event', event.event_type,
                    'state', event.state, 'reason', event.reason_code, 'at', event.created_at)
             FROM communication_outbox_events AS event
             JOIN communication_outbox AS job ON job.id = event.outbox_id
             WHERE job.user_id = $1 ORDER BY event.id",
        )
        .erase(&[Erase::Kept("It says that something was sent, without address or content.")])
        .months(Category::Delivery, "created_at")
        .codes(&["channel", "category", "event_type", "state", "reason_code"]),
    table("communication_control_events", "Changes of what may be sent.")
        .people(&["user_id"])
        .personal(&["actor_subject_hmac"])
        .rows("deliverySettingHistory", MINE, &["actor_subject_hmac"])
        .erase(&[Erase::Kept("It says that a choice was made, without address or content.")])
        .months(Category::Delivery, "created_at")
        .codes(&["control_type", "channel", "category", "action", "reason_code"]),
    table("communication_outbox", "Email and SMS to send, without their text.")
        .people(&["user_id"])
        .personal(&["destination_hmac", "destination_masked", "provider_message_hmac"])
        .rows("emailAndSms", MINE, &[
            "destination_hmac", "provider_message_hmac", "idempotency_key", "payload_identity",
            "lease_until",
        ])
        .erase(&[Erase::BuiltIn(
            "What waits is not sent any more, and every address is removed.",
        )])
        .months_if(
            Category::Delivery,
            "created_at",
            "state IN ('sent', 'dead', 'suppressed') AND NOT EXISTS (
                SELECT 1 FROM communication_outbox_events WHERE outbox_id = row_of.id)",
        )
        .codes(&["channel", "category", "template_key", "payload_identity", "idempotency_key", "state", "lease_owner", "provider_key", "last_reason_code", "notice_type"]),
    table("communication_blocks", "Addresses that must not get anything any more.")
        .personal(&["address_hmac"])
        .not_exported("A digest without an account.")
        .erase(&[Erase::Kept("A digest without an account. It keeps us from writing again.")])
        .months(Category::Delivery, "created_at")
        .codes(&["channel", "reason"]),
    table("communication_verified_contacts", "That an address was confirmed.")
        .people(&["user_id"])
        .personal(&["destination_hmac", "destination_masked"])
        .rows("verifiedContacts", MINE, &["destination_hmac"])
        .erase(&[Erase::BuiltIn("Deleted together with the outbox.")])
        .sooner("The communication retention deletes it at its own date.")
        .codes(&["channel", "verification_method"]),
    table("communication_contact_versions", "Counts changes of an address.")
        .people(&["user_id"])
        .rows("contactVersions", MINE, &[])
        .erase(&[Erase::BuiltIn("Deleted together with the outbox.")])
        .account()
        .codes(&["channel"]),
    table("communication_channel_policies", "Which kinds of messages are on.")
        .codes(&["channel", "category", "provider_key"]),
    table("communication_channel_status", "Whether email and SMS work.")
        .codes(&["channel", "state", "reason", "provider_key"]),
    table("communication_sms_settings", "Limits for SMS.")
        .codes(&["player_daily_micros", "player_monthly_micros", "allowed_prefixes"]),
    table("communication_email_settings", "Whether game messages go out by email."),
    table("sign_in_provider_roles", "Which groups of a sign-in provider give which role.")
        .codes(&["provider", "label", "configured", "chosen"]),
    table("communication_templates", "The kinds of email and SMS.")
        .codes(&["channel", "template_key", "category", "provider_template_key"]),
    table("sms_service_settings", NOT_IN_USE).staff(&["updated_by"])
        .codes(&["service_url", "api_key", "default_channel", "fallback_channels"]),
    table("notification_preferences", "What the player wants to be told.")
        .people(&["user_id"])
        .rows("notificationPreferences", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account(),
    table("notification_types", "The kinds of notifications.")
        .codes(&["type_name", "category", "description", "icon", "outbound_category"]),
    // --- Privacy ----------------------------------------------------------------
    table("privacy_export_artifacts", "The files of an export, encrypted.")
        .people(&["user_id"])
        .personal(&["ciphertext"])
        .rows("dataExports", MINE, &[
            "ciphertext", "encryption_key_id", "encryption_nonce", "plaintext_sha256",
            "download_token_digest",
        ])
        .erase(&[Erase::Change(
            "ciphertext = NULL, encryption_key_id = NULL, encryption_nonce = NULL,
             plaintext_sha256 = NULL, download_token_digest = NULL, token_issued_at = NULL,
             token_expires_at = NULL, purged_at = now()",
            "user_id = $1 AND purged_at IS NULL",
        )])
        .keep_with("gdpr_requests")
        .codes(&["encryption_key_id", "encryption_nonce", "plaintext_sha256", "download_token_digest"]),
    table("privacy_outbox", "Work to do for a request.")
        .people(&["user_id"])
        .rows("privacyOutbox", MINE, &["dedupe_key", "lease_owner", "lease_expires_at"])
        .erase(&[Erase::Kept(EVIDENCE)])
        .keep_with("gdpr_requests")
        .codes(&["event_type", "dedupe_key", "status", "lease_owner", "last_error_code"]),
    table("privacy_admin_decisions", "What staff decided about a request.")
        .people(&["user_id"])
        .staff(&["admin_user_id"])
        .rows("privacyAdminDecisions", MINE, &["admin_user_id"])
        .erase(&[Erase::Kept(EVIDENCE)])
        .keep_with("gdpr_requests")
        .codes(&["decision", "reason_code"]),
    table("privacy_request_events", "The course of a request.")
        .people(&["user_id"])
        .staff(&["actor_user_id"])
        .rows("privacyRequestEvents", MINE, &["actor_user_id", "dedupe_key"])
        .erase(&[Erase::Kept(EVIDENCE)])
        .keep_with("gdpr_requests")
        .codes(&["event_type", "from_status", "to_status", "actor_type", "reason_code", "dedupe_key"]),
    table("privacy_execution_events", "What was done for a request.")
        .people(&["user_id"])
        .staff(&["actor_user_id"])
        .personal(&["subject_hmac"])
        .rows("privacyExecutionEvents", MINE, &["actor_user_id", "dedupe_key", "subject_hmac"])
        .erase(&[Erase::Kept(EVIDENCE)])
        .keep_with("gdpr_requests")
        .codes(&["action", "actor_type", "reason_code", "field_names", "dedupe_key"]),
    table("privacy_correction_executions", "Which fields were corrected.")
        .people(&["user_id"])
        .rows("privacyCorrections", MINE, &[])
        .erase(&[Erase::Kept(EVIDENCE)])
        .keep_with("gdpr_requests")
        .codes(&["applied_fields"]),
    table("privacy_erasure_executions", "That an account was erased.")
        .people(&["user_id"])
        .personal(&["subject_hmac"])
        .rows("privacyErasures", MINE, &["subject_hmac"])
        .erase(&[Erase::Kept(
            "The proof of the erasure, and the list for repeating it after a restore.",
        )])
        .keep_with("gdpr_requests"),
    table("gdpr_requests", "Privacy requests.")
        .people(&["user_id"])
        .staff(&["cancelled_by_user_id", "legal_hold_by_admin_id", "legal_hold_released_by_admin_id"])
        .personal(&["request_payload_ciphertext", "requester_ip_digest"])
        .rows("privacyRequests", MINE, &[
            "requester_ip_digest", "request_payload_ciphertext", "payload_key_id",
            "payload_nonce", "payload_sha256", "legal_hold_by_admin_id",
            "legal_hold_released_by_admin_id", "cancelled_by_user_id", "idempotency_key",
        ])
        .erase(&[
            Erase::Change(
                "request_payload_ciphertext = NULL, payload_key_id = NULL,
                 payload_nonce = NULL, payload_sha256 = NULL",
                "user_id = $1 AND request_payload_ciphertext IS NOT NULL",
            ),
            Erase::Change("requester_ip_digest = NULL", "user_id = $1 AND requester_ip_digest IS NOT NULL"),
        ])
        .months_if(
            Category::PrivacyEvidence,
            "retention_until",
            "status IN ('completed', 'cancelled', 'rejected')",
        )
        .codes(&["request_type", "status", "idempotency_key", "request_source", "payload_key_id", "payload_nonce", "payload_sha256", "cancellation_reason_code", "legal_hold_reason_code", "status_before_legal_hold"]),
    table("privacy_legal_holds", "That the data of an account must stay.")
        .people(&["user_id"])
        .staff(&["placed_by", "released_by"])
        .personal(&["reason", "release_reason"])
        .rows("legalHolds", MINE, &["placed_by", "released_by", "reason", "release_reason"])
        .erase(&[Erase::BuiltIn(
            "The database takes the texts out when the account is emptied (step 279).",
        )])
        .months_if(Category::PrivacyEvidence, "released_at", "released_at IS NOT NULL"),
    table("privacy_restriction_events", "That the use of the data was restricted.")
        .people(&["user_id"])
        .staff(&["actor_user_id"])
        .rows("privacyRestrictions", MINE, &["actor_user_id"])
        .erase(&[Erase::Kept(EVIDENCE)])
        .months(Category::PrivacyEvidence, "created_at")
        .codes(&["request_id", "action", "actor_type", "reason_code"]),
    table("privacy_consent_events", "Every change of a consent.")
        .people(&["user_id"])
        .staff(&["changed_by_user_id"])
        .personal(&["proof_digest"])
        .rows("consentHistory", MINE, &["changed_by_user_id", "proof_digest"])
        .erase(&[Erase::Kept(EVIDENCE)])
        .months_if(
            Category::PrivacyEvidence,
            "created_at",
            "NOT EXISTS (SELECT 1 FROM privacy_consents AS current
                         WHERE current.user_id = row_of.user_id
                           AND current.purpose = row_of.purpose
                           AND current.channel = row_of.channel
                           AND current.version = row_of.consent_version)",
        )
        .codes(&["purpose", "channel", "status", "lawful_basis", "policy_version", "actor_type"]),
    table("privacy_consents", "The consents that apply.")
        .people(&["user_id"])
        .personal(&["proof_digest"])
        .rows("consents", MINE, &["proof_digest"])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["purpose", "channel", "status", "lawful_basis", "policy_version"]),
    table("privacy_communication_preference_events", "Every change of what may be sent.")
        .people(&["user_id"])
        .staff(&["changed_by_user_id"])
        .rows("communicationPreferenceHistory", MINE, &["changed_by_user_id"])
        .erase(&[Erase::Kept(EVIDENCE)])
        .months_if(
            Category::PrivacyEvidence,
            "created_at",
            "NOT EXISTS (SELECT 1 FROM privacy_communication_preferences AS current
                         WHERE current.user_id = row_of.user_id
                           AND current.channel = row_of.channel
                           AND current.category = row_of.category
                           AND current.version = row_of.preference_version)",
        )
        .codes(&["channel", "category", "actor_type"]),
    table("privacy_communication_preferences", "What may be sent.")
        .people(&["user_id"])
        .rows("communicationPreferences", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["channel", "category"]),
    table("privacy_retention_runs", "Which old files and evidence were removed.")
        .staff(&["actor_user_id"])
        .months(Category::PrivacyEvidence, "created_at")
        .codes(&["actor_type", "reason_code"]),
    table("privacy_retention_settings", "How long evidence is kept.")
        .staff(&["changed_by_admin_id"])
        .months_if(
            Category::PrivacyEvidence,
            "created_at",
            "id < (SELECT max(id) FROM privacy_retention_settings AS later
                   WHERE later.universe_id = row_of.universe_id)",
        )
        .codes(&["reason_code"]),
    table("retention_settings", "How long the records of a category are kept.").staff(&["changed_by"])
        .codes(&["category", "reason"]),
    table("retention_approvals", "That an admin allowed the daily deletion.").staff(&["approved_by"])
        .codes(&["reason", "counted"]),
    table("retention_runs", "The daily deletion.").months(Category::System, "started_at")
        .codes(&["worker"]),
    table("retention_run_counts", "How many records each deletion removed.").keep_with("retention_runs")
        .codes(&["rule", "category", "last_error"]),
    // --- Messages, chat, notifications -------------------------------------------
    table("moderation_case_messages", "Which messages a report is about.")
        .personal(&["evidence_subject", "evidence_content"])
        .held("SELECT accused_id FROM moderation_cases WHERE id = row_of.case_id")
        .not_exported("Private moderation evidence. Exporting it would disclose another player's report.")
        .erase(&[Erase::With("messages")])
        .keep_with("moderation_cases"),
    table("messages", "Messages between players.")
        .people(&["from_user_id", "to_user_id"])
        .personal(&["subject", "content", "metadata"])
        // Without what the other side did with a message: read or deleted it. A
        // circular is one row for each member; only the player's own copy.
        .query(
            "messages",
            "SELECT CASE WHEN message.to_user_id = $1
                         THEN to_jsonb(message) - ARRAY['sender_deleted_at', 'command_id']
                         ELSE to_jsonb(message) - ARRAY['recipient_deleted_at', 'is_read']
                    END - 'request_fingerprint'
             FROM messages AS message
             WHERE (message.to_user_id = $1
                OR (message.from_user_id = $1 AND message.message_type <> 'alliance_circular'))
               AND message.metadata->>'retractedAt' IS NULL
             ORDER BY message.id",
        )
        // What others received stays theirs. The sender is then an emptied
        // account, shown as a deleted player.
        .erase(&[
            Erase::Delete("to_user_id = $1"),
            Erase::Change("command_id = NULL, request_fingerprint = NULL", "from_user_id = $1"),
        ])
        .months_if(
            Category::Messages,
            "sent_at",
            "NOT EXISTS (SELECT 1 FROM moderation_case_messages AS part
                         JOIN moderation_cases AS open_case ON open_case.id = part.case_id
                         WHERE part.message_id = row_of.id AND open_case.status = 'open')",
        )
        .codes(&["message_type", "command_id", "request_fingerprint"]),
    table("alliance_circulars", "That a message to the whole alliance was sent.")
        .people(&["sender_id"])
        .rows("allianceCirculars", "sender_id = $1", &["command_id"])
        .erase(&[Erase::Change("sender_id = NULL", "sender_id = $1")])
        .months(Category::Messages, "created_at")
        .codes(&["command_id", "recipients"]),
    table("chat_message_reactions", "Reactions to global chat lines.")
        .people(&["user_id"])
        .rows("chatReactions", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .keep_with("chat_messages")
        .codes(&["reaction_type"]),
    table("chat_messages", "Lines in the chat.")
        .people(&["user_id"])
        .staff(&["flagged_by", "pinned_by"])
        .personal(&["message", "flag_reason", "edit_history"])
        .rows("chatMessages", MINE, &[
            "request_fingerprint", "command_id", "flagged_by", "flag_reason", "pinned_by",
        ])
        .erase(&[Erase::Delete(MINE)])
        .months_if(
            Category::Chat,
            "sent_at",
            "NOT EXISTS (SELECT 1 FROM moderation_cases AS open_case
                         WHERE open_case.subject_kind = 'chat_line'
                           AND open_case.subject_id = row_of.id AND open_case.status = 'open')",
        )
        .codes(&["message_type", "reference_type", "reference_id", "command_id", "request_fingerprint"]),
    table("chat_restrictions", "Who may not write in the chat.")
        .people(&["user_id"])
        .staff(&["restricted_by"])
        .personal(&["reason"])
        .rows("chatRestrictions", MINE, &["restricted_by"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Moderation, "expires_at")
        .codes(&["restriction_type"]),
    table("chat_channels", "The channels of the chat.")
        .codes(&["channel_name", "channel_type", "description"]),
    table("notifications", "What the game told a player.")
        .people(&["user_id"])
        .personal(&["title", "message", "metadata"])
        .rows("notifications", MINE, &[])
        .erase(&[
            Erase::Delete(MINE),
            Erase::Kept("What others were told, which names nobody: a notice holds numbers of accounts, and its text is written when it is read."),
        ])
        .months(Category::Notifications, "created_at")
        .codes(&["action_url", "action_label", "reference_type", "reference_id"]),
    table("private_messages", NOT_IN_USE)
        .people(&["sender_id"])
        .personal(&["message"])
        .held("SELECT unnest(ARRAY[user1_id, user2_id]) FROM private_conversations
               WHERE id = row_of.conversation_id")
        .query(
            "privateMessages",
            "SELECT to_jsonb(line) FROM private_messages AS line
             JOIN private_conversations AS talk ON talk.id = line.conversation_id
             WHERE $1 IN (talk.user1_id, talk.user2_id) ORDER BY line.id",
        )
        .erase(&[Erase::Delete(
            "sender_id = $1 OR conversation_id IN
                (SELECT id FROM private_conversations WHERE $1 IN (user1_id, user2_id))",
        )])
        .months(Category::Messages, "created_at"),
    table("private_conversations", NOT_IN_USE)
        .people(&["user1_id", "user2_id"])
        .rows("privateConversations", "$1 IN (user1_id, user2_id)", &[])
        .erase(&[Erase::Delete("$1 IN (user1_id, user2_id)")])
        .months_if(
            Category::Messages,
            "created_at",
            "NOT EXISTS (SELECT 1 FROM private_messages WHERE conversation_id = row_of.id)",
        )
        .codes(&["user1_unread_count", "user2_unread_count"]),
    table("alliance_chat", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["message"])
        .rows("allianceChat", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Chat, "sent_at"),
    table("alliance_message_reactions", NOT_IN_USE)
        .people(&["user_id"])
        .rows("allianceMessageReactions", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .keep_with("alliance_messages")
        .codes(&["reaction_type"]),
    table("alliance_messages", NOT_IN_USE)
        .people(&["sender_id"])
        .personal(&["subject", "content"])
        .rows("allianceMessages", "sender_id = $1", &[])
        .erase(&[Erase::Delete("sender_id = $1")])
        .months(Category::Messages, "created_at")
        .codes(&["message_type"]),
    table("shard_chat_messages", NOT_IN_USE)
        .people(&["sender_id", "recipient_id"])
        .personal(&["content", "metadata"])
        .rows("oldChatMessages", "$1 IN (sender_id, recipient_id)", &["metadata"])
        .erase(&[Erase::Delete("$1 IN (sender_id, recipient_id)")])
        .months(Category::Chat, "sent_at")
        .codes(&["message_id", "sender_server_id", "channel", "delivered_servers"]),
    table("cross_server_messages", NOT_IN_USE)
        .personal(&["payload"])
        .not_exported("Work between servers, which is empty.")
        .erase(&[Erase::Delete("payload ->> 'userId' = $1::INTEGER::TEXT")])
        .months(Category::System, "created_at")
        .codes(&["source_server_id", "target_server_id", "message_type", "status", "lease_owner", "last_error"]),
    // --- Battles, espionage and missiles --------------------------------------------
    table("combat_report_participants", "Whose fleets fought in a battle.")
        .people(&["user_id"])
        // The player's own fleets, also in battles led by others. Nothing of the
        // others, not even that they took part.
        .query(
            "battleParticipations",
            "SELECT to_jsonb(row_data) FROM (
                SELECT part.report_id, part.side, part.slot, part.fleet_id, report.winner,
                       report.fought_at, report.target_kind, report.planet_galaxy AS galaxy,
                       report.planet_system AS system, report.planet_position AS position,
                       part.technology, part.forces, part.losses, part.rebuilt,
                       part.cargo_capacity, part.cargo_kept, part.loot_metal,
                       part.loot_crystal, part.loot_deuterium
                FROM combat_report_participants AS part
                JOIN combat_reports AS report ON report.id = part.report_id
                WHERE part.user_id = $1
                ORDER BY part.report_id, part.side, part.slot) AS row_data",
        )
        .erase(&[Erase::Kept(OTHER_SIDE)])
        .keep_with("combat_reports")
        .codes(&["side", "technology", "forces", "losses", "rebuilt"]),
    table("combat_report_shares", "Which battle reports a player shows to the alliance.")
        .people(&["shared_by"])
        .rows("sharedBattleReports", "shared_by = $1", &["shared_by"])
        .erase(&[Erase::Delete("shared_by = $1")])
        .keep_with("combat_reports"),
    table("combat_reports", "Battle reports.")
        .people(&["attacker_id", "defender_id"])
        .held("SELECT user_id FROM combat_report_participants WHERE report_id = row_of.id
               UNION ALL SELECT unnest(ARRAY[row_of.attacker_id, row_of.defender_id])")
        // The player's own side and the shared outcome. The opponent's forces,
        // losses and technology are left out, and so are the rounds, which mix
        // both sides.
        .query(
            "combatReports",
            "SELECT jsonb_build_object(
                    'id', report.id, 'role', own.side, 'winner', report.winner,
                    'fought_at', report.fought_at, 'target_kind', report.target_kind,
                    'galaxy', report.planet_galaxy, 'system', report.planet_system,
                    'position', report.planet_position,
                    'forces', to_jsonb(report) -> (own.side || '_forces'),
                    'losses', to_jsonb(report) -> (own.side || '_losses'),
                    'technology', to_jsonb(report) -> (own.side || '_technology'),
                    'loot_metal', report.loot_metal, 'loot_crystal', report.loot_crystal,
                    'loot_deuterium', report.loot_deuterium,
                    'debris_metal', report.debris_metal, 'debris_crystal', report.debris_crystal,
                    'moon_destruction', report.moon_destruction,
                    'moon_creation', report.moon_creation)
                 || CASE WHEN own.side = 'defender'
                         THEN jsonb_build_object('defense_rebuilt', report.defense_rebuilt)
                         ELSE '{}'::JSONB END
             FROM combat_reports AS report
             CROSS JOIN LATERAL (
                 SELECT CASE WHEN report.attacker_id = $1
                             THEN 'attacker' ELSE 'defender' END AS side) AS own
             WHERE $1 IN (report.attacker_id, report.defender_id) ORDER BY report.id",
        )
        // Until everyone who fought is erased.
        .erase(&[Erase::Delete(
            "$1 IN (attacker_id, defender_id, (SELECT user_id FROM combat_report_participants
                                               WHERE report_id = combat_reports.id AND user_id = $1
                                               LIMIT 1))
             AND NOT EXISTS (
                SELECT 1 FROM users AS other
                WHERE (other.id IN (combat_reports.attacker_id, combat_reports.defender_id)
                       OR other.id IN (SELECT user_id FROM combat_report_participants
                                       WHERE report_id = combat_reports.id))
                  AND other.id <> $1 AND other.privacy_erased_at IS NULL)",
        ), Erase::Kept(OTHER_SIDE)])
        .months(Category::Reports, "fought_at")
        .codes(&["rounds", "winner", "attacker_losses", "defender_losses", "attacker_allies", "target_kind", "attacker_forces", "defender_forces", "attacker_technology", "defender_technology", "defense_rebuilt", "moon_destruction", "battle_seed", "battle_input", "moon_creation"]),
    table("espionage_reports", "Espionage reports.")
        .people(&["spy_id", "target_owner_id"])
        // Without what they revealed about the target. A target is not told of
        // the report, as in the game.
        .rows("espionageReports", "spy_id = $1", &[
            "target_owner_id", "resources", "ships", "defenses", "buildings", "research",
            "counter_espionage_chance",
        ])
        .erase(&[
            Erase::Delete(
                "spy_id = $1 OR (target_owner_id = $1 AND EXISTS (
                    SELECT 1 FROM users WHERE id = espionage_reports.spy_id
                                          AND privacy_erased_at IS NOT NULL))",
            ),
            Erase::Kept(OTHER_SIDE),
        ])
        .months(Category::Reports, "created_at")
        .codes(&["target_kind", "detail_level", "resources", "ships", "defenses", "buildings", "research"]),
    table("missile_attacks", "Attacks with missiles.")
        .people(&["attacker_id", "defender_id"])
        .query(
            "missileAttacks",
            "SELECT to_jsonb(attack) - ARRAY['command_id', 'request_fingerprint', 'impact_input',
                                             'failed_attempts', 'retry_at', 'attacker_id',
                                             'defender_id']
                    - CASE WHEN attack.defender_id = $1
                           THEN ARRAY['origin_planet_id'] ELSE ARRAY['target_planet_id'] END
                    || jsonb_build_object('role', CASE WHEN attack.attacker_id = $1
                                                       THEN 'attacker' ELSE 'defender' END)
             FROM missile_attacks AS attack
             WHERE $1 IN (attack.attacker_id, attack.defender_id)
               AND (attack.attacker_id = $1 OR attack.status = 'resolved')
             ORDER BY attack.id",
        )
        .erase(&[
            Erase::Delete(
                "status = 'resolved' AND $1 IN (attacker_id, defender_id) AND EXISTS (
                    SELECT 1 FROM users
                    WHERE id = CASE WHEN missile_attacks.attacker_id = $1
                                    THEN missile_attacks.defender_id
                                    ELSE missile_attacks.attacker_id END
                      AND (id = $1 OR privacy_erased_at IS NOT NULL))",
            ),
            Erase::Kept(OTHER_SIDE),
        ])
        .months_if(Category::Reports, "launched_at", "status = 'resolved'")
        .codes(&["command_id", "request_fingerprint", "primary_target", "status", "outcome", "destroyed", "impact_input"]),
    table("war_battles", "Battles that count in an alliance war.")
        .people(&["attacker_user_id", "defender_user_id", "winner_user_id"])
        .rows("warBattles", "$1 IN (attacker_user_id, defender_user_id)", &[
            "attacker_user_id", "defender_user_id", "winner_user_id",
        ])
        .erase(&[Erase::Kept(OTHER_SIDE)])
        .months_if(
            Category::Reports,
            "battle_at",
            "NOT EXISTS (SELECT 1 FROM alliance_wars
                         WHERE id = row_of.war_id AND status <> 'ended')",
        )
        .codes(&["combat_id"]),
    table("war_participants", "How much each player did in an alliance war.")
        .people(&["user_id"])
        .rows("warParticipation", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .keep_with("alliance_wars"),
    table("combat_alerts", NOT_IN_USE)
        .people(&["attacker_id", "defender_id"])
        .personal(&["alert_data"])
        .rows("combatAlerts", "$1 IN (attacker_id, defender_id)", &["alert_data", "attacker_id", "defender_id"])
        .erase(&[Erase::Delete("$1 IN (attacker_id, defender_id)")])
        .months(Category::Reports, "created_at")
        .codes(&["combat_id", "alert_type"]),
    table("combat_events_precise", NOT_IN_USE).months(Category::Reports, "created_at")
        .codes(&["event_id", "event_type", "combat_id", "event_data"]),
    table("combat_rounds_precise", NOT_IN_USE).keep_with("combats_precise")
        .codes(&["attacker_ships_remaining", "defender_ships_remaining"]),
    table("combats_precise", NOT_IN_USE).months(Category::Reports, "created_at")
        .codes(&["winner", "final_data", "status"]),
    table("rip_attack", NOT_IN_USE)
        .people(&["attacker_id"])
        .rows("oldMoonAttacks", "attacker_id = $1", &["error_message"])
        .erase(&[Erase::Delete("attacker_id = $1")])
        .months(Category::Reports, "created_at")
        .codes(&["status", "error_message"]),
    table("rip_destroy_requests", NOT_IN_USE).months(Category::Reports, "created_at")
        .codes(&["mission_id", "source_moon_id", "target_moon_id", "status"]),
    // --- Fleets, orders and trade ------------------------------------------------------
    table("alliance_depot_supplies", "Deuterium from an alliance depot.")
        .people(&["host_user_id", "guest_user_id"])
        .query(
            "depotSupplies",
            "SELECT jsonb_build_object('id', supply.id,
                    'direction', CASE WHEN supply.host_user_id = $1
                                      THEN 'given' ELSE 'received' END,
                    'deuterium', supply.deuterium, 'hold_seconds', supply.hold_seconds,
                    'supplied_at', supply.supplied_at)
             FROM alliance_depot_supplies AS supply
             WHERE $1 IN (supply.host_user_id, supply.guest_user_id) ORDER BY supply.id",
        )
        .erase(&[Erase::Delete("$1 IN (host_user_id, guest_user_id)")])
        .months(Category::GameHistory, "supplied_at")
        .codes(&["planet_id", "command_id"]),
    table("alliance_depot_sessions", NOT_IN_USE)
        .people(&["guest_user_id"])
        .rows("depotSessions", "guest_user_id = $1", &["metadata"])
        .erase(&[Erase::Delete("guest_user_id = $1")])
        .months(Category::GameHistory, "created_at")
        .codes(&["status", "metadata"]),
    table("alliance_treasury_deliveries", "Fleets to and from an alliance treasury.")
        .people(&["user_id"])
        .rows("treasuryDeliveries", MINE, &["command_id"])
        .erase(&[
            Erase::Kept("The alliance's record of its treasury, which names accounts by number only."),
        ])
        .months_if(Category::GameHistory, "ended_at", "status <> 'under_way'")
        .codes(&["command_id", "direction", "status"]),
    table("alliance_treasury_entries", "Changes of an alliance treasury.")
        .people(&["user_id"])
        .rows("treasuryEntries", MINE, &["command_id", "metal_after", "crystal_after", "deuterium_after"])
        .erase(&[Erase::Kept(
            "The alliance's record of its treasury, which names accounts by number only.",
        )])
        .months(Category::GameHistory, "created_at")
        .codes(&["kind", "command_id"]),
    table("fair_play_transfers", "Direct transports and outstanding repayments.")
        .people(&["user_id", "recipient_id"])
        .query("directTransfers", "SELECT to_jsonb(t) - ARRAY['user_id','recipient_id','observed']
            || jsonb_build_object('sent',user_id=$1) FROM fair_play_transfers t
            WHERE $1 IN (user_id,recipient_id) ORDER BY delivered_at,fleet_id")
        .erase(&[Erase::Delete("user_id=$1 OR recipient_id=$1")])
        .months_if(Category::GameHistory, "delivered_at", "loan_cents=0 AND return_by < now() AND delivered_at < now() - INTERVAL '7 days'")
        .codes(&["fleet_id", "direction", "observed"]),
    table("market_listings", "Offers and trades.")
        .people(&["seller_id", "buyer_id"])
        .query(
            "marketTrades",
            "SELECT to_jsonb(listing) - ARRAY['command_id', 'buyer_command_id', 'seller_id',
                                              'buyer_id', 'seller_score', 'buyer_score',
                                              'auto_seller_fingerprint', 'auto_buyer_fingerprint']
                    - CASE WHEN listing.seller_id = $1
                           THEN ARRAY['buyer_planet_id', 'payment_fleet_id']
                           ELSE ARRAY['planet_id', 'goods_fleet_id', 'fuel_reserved'] END
                    || jsonb_build_object('role', CASE WHEN listing.seller_id = $1
                                                       THEN 'seller' ELSE 'buyer' END)
             FROM market_listings AS listing
             WHERE $1 IN (listing.seller_id, listing.buyer_id) ORDER BY listing.id",
        )
        .erase(&[
            Erase::BuiltIn("The market ends the open offers of an emptied account."),
            Erase::Kept(OTHER_SIDE),
        ])
        .months_if(Category::GameHistory, "ended_at", "status NOT IN ('open', 'under_way')")
        .codes(&["command_id", "offered_resource", "wanted_resource", "status", "end_reason", "buyer_command_id", "seller_score", "buyer_score", "auto_seller_fingerprint", "auto_buyer_fingerprint"]),
    table("trade_transactions", NOT_IN_USE)
        .people(&["seller_id", "buyer_id"])
        .rows("oldTrades", "$1 IN (seller_id, buyer_id)", &["seller_id", "buyer_id"])
        .erase(&[Erase::Kept(OTHER_SIDE)])
        .months(Category::GameHistory, "created_at")
        .codes(&["resource_given", "resource_received"]),
    table("trade_offers", NOT_IN_USE)
        .people(&["seller_id", "buyer_id"])
        .rows("oldTradeOffers", "$1 IN (seller_id, buyer_id)", &["seller_id", "buyer_id"])
        .erase(&[
            Erase::Delete("seller_id = $1 AND buyer_id IS NULL"),
            Erase::Kept(OTHER_SIDE),
        ])
        .months(Category::GameHistory, "created_at")
        .codes(&["offer_type", "resource_offered", "resource_wanted", "status"]),
    table("shard_market_listings", NOT_IN_USE)
        .people(&["seller_id", "buyer_id"])
        .rows("oldMarketListings", "$1 IN (seller_id, buyer_id)", &["seller_id", "buyer_id", "metadata"])
        .erase(&[Erase::Delete("$1 IN (seller_id, buyer_id)")])
        .months(Category::GameHistory, "created_at")
        .codes(&["listing_id", "seller_server_id", "resource_type", "status", "buyer_server_id", "metadata", "listing_type", "fleet_type", "wanted_type"]),
    table("acs_invitations", "Invitations to a joint attack.")
        .people(&["user_id", "invited_by"])
        // Whom the player invited is the other's data.
        .query(
            "jointAttackInvitations",
            "SELECT jsonb_build_object('id', invitation.id, 'group_id', invitation.group_id,
                    'status', invitation.status,
                    'direction', CASE WHEN invitation.user_id = $1
                                      THEN 'received' ELSE 'sent' END,
                    'created_at', invitation.created_at, 'answered_at', invitation.answered_at)
             FROM acs_invitations AS invitation
             WHERE $1 IN (invitation.user_id, invitation.invited_by) ORDER BY invitation.id",
        )
        .erase(&[Erase::Delete("$1 IN (user_id, invited_by)")])
        .months(Category::GameHistory, "created_at")
        .codes(&["status"]),
    table("fleet_mission_events", "The course of a fleet.")
        .staff(&["actor_user_id"])
        .held("SELECT user_id FROM fleets WHERE id = row_of.fleet_id")
        .query(
            "fleetEvents",
            "SELECT jsonb_build_object('fleet_id', event.fleet_id, 'sequence', event.sequence,
                                       'event', event.event_type, 'at', event.occurred_at)
             FROM fleet_mission_events AS event JOIN fleets ON fleets.id = event.fleet_id
             WHERE fleets.user_id = $1 ORDER BY event.id",
        )
        .erase(&[Erase::Kept(
            "Numbers and times of a fleet that may still be under way or in a report of others.",
        )])
        .months_if(
            Category::GameHistory,
            "occurred_at",
            "EXISTS (SELECT 1 FROM fleets WHERE id = row_of.fleet_id
                       AND terminal_at < retention_cutoff('game_history'))",
        )
        .codes(&["event_key", "event_type", "payload"]),
    table("fleet_mission_ships", "The ships of a fleet.")
        .held("SELECT user_id FROM fleets WHERE id = row_of.fleet_id")
        .query(
            "fleetShips",
            "SELECT to_jsonb(part) FROM fleet_mission_ships AS part
             JOIN fleets ON fleets.id = part.fleet_id WHERE fleets.user_id = $1
             ORDER BY part.fleet_id, part.ship_type",
        )
        .erase(&[Erase::Kept("Numbers of ships, under the number of the emptied account.")])
        .keep_with("fleets")
        .codes(&["ship_type"]),
    table("fleet_events", NOT_IN_USE)
        .held("SELECT user_id FROM fleets WHERE id = row_of.fleet_id")
        .query(
            "oldFleetEvents",
            "SELECT to_jsonb(event) FROM fleet_events AS event
             JOIN fleets ON fleets.id = event.fleet_id WHERE fleets.user_id = $1
             ORDER BY event.id",
        )
        .erase(&[Erase::Delete("fleet_id IN (SELECT id FROM fleets WHERE user_id = $1)")])
        .keep_with("fleets")
        .codes(&["event_type", "event_data"]),
    table("fleet_watchers", NOT_IN_USE)
        .people(&["user_id"])
        .rows("fleetWatches", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .keep_with("fleets")
        .codes(&["watch_type"]),
    table("fleet_movements_precise", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldFleetMovements", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::GameHistory, "created_at")
        .codes(&["ships", "status"]),
    table("debris_salvage", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["notes"])
        .rows("debrisSalvage", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::GameHistory, "start_time")
        .codes(&["salvage_type", "ship_types", "status", "resources_collected", "components_collected", "hazards_encountered", "alliance_id"]),
    table("fleets", "Fleets.")
        .people(&["user_id", "target_owner_id"])
        .rows("fleets", MINE, &[
            "target_owner_id", "command_id", "request_fingerprint", "resolution_seed",
            "resolution_owner", "resolution_expires_at", "resolution_started_at",
        ])
        .erase(&[Erase::Kept(
            "Numbers of ships and times. A fleet under way flies on, because others may be \
             part of the mission.",
        )])
        .months_if(
            Category::GameHistory,
            "terminal_at",
            "terminal_at IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM fleet_mission_events WHERE fleet_id = row_of.id)
             AND NOT EXISTS (SELECT 1 FROM market_listings
                             WHERE row_of.id IN (goods_fleet_id, payment_fleet_id)
                               AND status = 'under_way')
             AND NOT EXISTS (SELECT 1 FROM alliance_treasury_deliveries
                             WHERE fleet_id = row_of.id AND status = 'under_way')
             AND NOT EXISTS (SELECT 1 FROM debris_salvage WHERE fleet_id = row_of.id)",
        )
        .codes(&["mission_type", "ships", "status", "command_id", "request_fingerprint", "resolution_seed", "origin_kind", "target_kind", "resolution_owner", "result"]),
    table("acs_group_members", "Who took part in a joint attack.")
        .people(&["user_id"])
        .rows("jointAttacks", MINE, &[])
        .erase(&[
            Erase::Delete(
                "user_id = $1 AND fleet_id IS NULL AND NOT EXISTS (
                    SELECT 1 FROM acs_groups
                    WHERE id = acs_group_members.group_id AND creator_id = $1)",
            ),
            Erase::Kept("The record of a mission of several players, by number only."),
        ])
        .keep_with("acs_groups"),
    table("acs_groups", "Joint attacks.")
        .people(&["creator_id"])
        .personal(&["notes"])
        .rows("jointAttackGroups", "creator_id = $1", &[])
        .erase(&[
            Erase::Change("notes = NULL", "creator_id = $1 AND notes IS NOT NULL"),
            Erase::Kept("The record of a mission of several players, by number only."),
        ])
        .months_if(
            Category::GameHistory,
            "created_at",
            "status IN ('completed', 'cancelled', 'arrived')
             AND NOT EXISTS (SELECT 1 FROM fleets WHERE acs_group_id = row_of.id)",
        )
        .codes(&["mission_type", "target_kind", "status"]),
    table("construction_queue", "Orders for buildings.")
        .held("SELECT user_id FROM planets WHERE id = row_of.planet_id
               UNION ALL SELECT user_id FROM moons WHERE id = row_of.moon_id")
        .query(
            "constructionQueue",
            "SELECT to_jsonb(item) - ARRAY['attempts', 'next_attempt_at', 'failure_reason']
             FROM construction_queue AS item
             WHERE item.planet_id IN (SELECT id FROM planets WHERE user_id = $1)
                OR item.moon_id IN (SELECT id FROM moons WHERE user_id = $1) ORDER BY item.id",
        )
        .erase(&[Erase::Kept("Numbers of the game, under the number of the emptied account.")])
        .months_if(
            Category::GameHistory,
            "end_time",
            "status IN ('completed', 'failed', 'cancelled', 'legacy_unclassified')
             AND refund_state IS DISTINCT FROM 'owed'",
        )
        .codes(&["building_type", "location_type", "status", "failure_reason", "refund_state"]),
    table("research_queue", "Orders for research.")
        .people(&["user_id"])
        .rows("researchQueue", MINE, &["attempts", "next_attempt_at", "failure_reason"])
        .erase(&[Erase::Kept("Numbers of the game, under the number of the emptied account.")])
        .months_if(
            Category::GameHistory,
            "end_time",
            "status IN ('completed', 'failed', 'cancelled', 'legacy_unclassified')
             AND refund_state IS DISTINCT FROM 'owed'",
        )
        .codes(&["research_type", "status", "failure_reason", "refund_state", "linked_planet_ids"]),
    table("shipyard_queue", "Orders for ships and defenses.")
        .held("SELECT user_id FROM planets WHERE id = row_of.planet_id
               UNION ALL SELECT user_id FROM moons WHERE id = row_of.moon_id")
        .query(
            "shipyardQueue",
            "SELECT to_jsonb(item) - ARRAY['attempts', 'next_attempt_at', 'failure_reason']
             FROM shipyard_queue AS item
             WHERE item.planet_id IN (SELECT id FROM planets WHERE user_id = $1)
                OR item.moon_id IN (SELECT id FROM moons WHERE user_id = $1) ORDER BY item.id",
        )
        .erase(&[Erase::Kept("Numbers of the game, under the number of the emptied account.")])
        .months_if(
            Category::GameHistory,
            "end_time",
            "status IN ('completed', 'failed', 'cancelled', 'legacy_unclassified')
             AND refund_state IS DISTINCT FROM 'owed'",
        )
        .codes(&["unit_type", "location_type", "status", "failure_reason", "refund_state"]),
    table("gameplay_commands", "Orders that were sent with a key, and their answers.")
        .people(&["user_id"])
        .personal(&["answer"])
        .rows("ordersWithAKey", MINE, &["fingerprint"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::GameHistory, "created_at")
        .codes(&["command_id", "fingerprint"]),
    table("phalanx_scans", "Use of the sensor phalanx.")
        .people(&["user_id"])
        .rows("phalanxScans", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::GameHistory, "scanned_at"),
    table("player_sitting","Consent to perform defensive actions while another player is away.")
        .people(&["owner_id","sitter_id"])
        .personal(&["token_hash"])
        .rows("sitting","owner_id=$1 OR sitter_id=$1",&["token_hash"])
        .erase(&[Erase::Delete("owner_id=$1 OR sitter_id=$1")])
        .account(),
    table("planet_relocations", "Planet moves used for the account limit and cooldown.")
        .people(&["user_id"])
        .rows("planetRelocations", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["planet_id"]),
    table("planet_abandonments", "Colonies that were given up.")
        .people(&["user_id"])
        .rows("abandonedPlanets", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::GameHistory, "abandoned_at")
        .codes(&["planet_id", "lost"]),
    table("space_dock_wrecks", "Ships that can be repaired.")
        .people(&["user_id"])
        .rows("spaceDockWrecks", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::GameHistory, "expires_at")
        .codes(&["ships"]),
    table("gameplay_modifiers", "Bonuses in the game.")
        .people(&["user_id"])
        .rows("gameplayModifiers", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months_if(Category::GameHistory, "ends_at", "ends_at IS NOT NULL AND user_id IS NOT NULL")
        .codes(&["effect", "source"]),
    table("debris_claims", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["claim_reason"])
        .rows("debrisClaims", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::GameHistory, "claim_start")
        .codes(&["alliance_id", "claim_type"]),
    table("debris_cleanup", NOT_IN_USE)
        .staff(&["cleanup_crew"])
        .months(Category::GameHistory, "scheduled_at")
        .codes(&["cleanup_type", "status", "resources_recovered", "cleanup_reason"]),
    table("debris_events", NOT_IN_USE)
        .people(&["attacker_id", "defender_id"])
        .personal(&["metadata"])
        .rows("debrisEvents", "$1 IN (attacker_id, defender_id)", &["attacker_id", "defender_id", "metadata"])
        .erase(&[Erase::Delete("$1 IN (attacker_id, defender_id)")])
        .months(Category::GameHistory, "timestamp")
        .codes(&["event_type", "ships_destroyed", "combat_result"]),
    table("debris_resources", NOT_IN_USE)
        .people(&["collected_by"])
        .rows("debrisResources", "collected_by = $1", &[])
        .erase(&[Erase::Change("collected_by = NULL", "collected_by = $1")])
        .months(Category::GameHistory, "created_at")
        .codes(&["resource_type", "resource_subtype", "quality_grade"]),
    table("combat_debris", NOT_IN_USE)
        .people(&["claimed_by"])
        .rows("claimedDebris", "claimed_by = $1", &["metadata"])
        .erase(&[Erase::Change("claimed_by = NULL", "claimed_by = $1")])
        .months_if(
            Category::GameHistory,
            "created_at",
            "NOT EXISTS (SELECT 1 FROM debris_events WHERE debris_id = row_of.id)",
        )
        .codes(&["debris_type", "created_by_combat_id", "metadata"]),
    table("salvage_statistics", NOT_IN_USE)
        .people(&["user_id"])
        .rows("salvageStatistics", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["salvage_rank"]),
    table("player_component_inventory", NOT_IN_USE)
        .people(&["user_id"])
        .rows("shipComponents", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["acquired_from", "equipped_to_ship"]),
    // --- Alliances -----------------------------------------------------------------------
    table("alliance_history", "What happened in an alliance.")
        .people(&["related_user_id"])
        .personal(&["description", "metadata"])
        .rows("allianceHistory", "related_user_id = $1", &["metadata"])
        .erase(&[Erase::Change("metadata = NULL", "related_user_id = $1 AND metadata IS NOT NULL")])
        .months(Category::GameHistory, "created_at")
        .codes(&["event_type"]),
    table("alliance_applications", "Applications to an alliance.")
        .people(&["user_id"])
        .staff(&["reviewed_by"])
        .personal(&["message"])
        .rows("allianceApplications", MINE, &["reviewed_by"])
        .erase(&[Erase::Delete(MINE)])
        .months_if(Category::GameHistory, "created_at", "status <> 'pending'")
        .codes(&["status"]),
    table("alliance_invitations", "Invitations to an alliance.")
        .people(&["user_id", "invited_by"])
        .query(
            "allianceInvitations",
            "SELECT to_jsonb(invitation) - ARRAY['user_id', 'invited_by']
                    || jsonb_build_object('direction', CASE WHEN invitation.user_id = $1
                                                            THEN 'received' ELSE 'sent' END)
             FROM alliance_invitations AS invitation
             WHERE $1 IN (invitation.user_id, invitation.invited_by) ORDER BY invitation.id",
        )
        .erase(&[
            Erase::Delete(MINE),
            Erase::Change("invited_by = NULL", "invited_by = $1"),
        ])
        .months(Category::GameHistory, "expires_at")
        .codes(&["status"]),
    table("alliance_contributions", NOT_IN_USE)
        .people(&["user_id"])
        .rows("allianceContributions", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::GameHistory, "contributed_at")
        .codes(&["contribution_type"]),
    table("alliance_announcements", "Notices of an alliance to its members.")
        .people(&["created_by"])
        .personal(&["title", "content", "metadata"])
        .rows("allianceAnnouncements", "created_by = $1", &["metadata"])
        .erase(&[
            Erase::Change("created_by = NULL, metadata = NULL", "created_by = $1"),
            Erase::Kept("The alliance's own notice, without its writer."),
        ])
        .months_if(Category::GameHistory, "created_at", "COALESCE(is_pinned, FALSE) = FALSE"),
    table("alliance_members", "Who is in which alliance.")
        .people(&["user_id"])
        .query(
            "allianceMemberships",
            "SELECT to_jsonb(member) || jsonb_build_object('alliance_name', alliances.name,
                                                           'alliance_tag', alliances.tag)
             FROM alliance_members AS member JOIN alliances ON alliances.id = member.alliance_id
             WHERE member.user_id = $1",
        )
        .erase(&[Erase::BuiltIn(
            "The account leaves the alliance. A founder's place goes to the next member first.",
        )])
        .account()
        .codes(&["role"]),
    table("alliance_logos", "Pictures of alliances.")
        .people(&["uploaded_by"])
        .personal(&["image"])
        .rows("allianceLogos", "uploaded_by = $1", &["image"])
        .erase(&[
            Erase::Change("uploaded_by = NULL", "uploaded_by = $1"),
            Erase::Kept("The alliance's picture, without the one who uploaded it."),
        ])
        .account()
        .codes(&["content_type"]),
    table("alliances", "Alliances.")
        .people(&["founder_id"])
        .personal(&["description", "admin_notes", "auto_application_notes"])
        .query(
            "foundedAlliances",
            "SELECT jsonb_build_object('id', id, 'name', name, 'tag', tag,
                                       'description', description, 'created_at', created_at)
             FROM alliances WHERE founder_id = $1",
        )
        .erase(&[
            Erase::BuiltIn("The founder's place goes to another member, or the alliance ends."),
            Erase::Kept("The alliance belongs to its members."),
        ])
        .account()
        .codes(&["name", "tag", "alliance_class", "monitoring_status", "verification_status", "logo_url", "banner_url", "color_primary", "color_secondary", "logo_preset"]),
    table("diplomatic_proposals", "Proposals between alliances.")
        .people(&["proposed_by", "reviewed_by"])
        .personal(&["terms"])
        .rows("diplomaticProposals", "proposed_by = $1", &["reviewed_by"])
        .erase(&[Erase::Kept("A record of two alliances, by number only.")])
        .months_if(Category::GameHistory, "created_at", "status <> 'pending'")
        .codes(&["status"]),
    table("diplomatic_relations", "Treaties between alliances.")
        .people(&["proposed_by", "approved_by"])
        .personal(&["treaty_terms"])
        .rows("diplomaticRelations", "$1 IN (proposed_by, approved_by)", &["proposed_by", "approved_by"])
        .erase(&[Erase::Kept("A record of two alliances, by number only.")])
        .months_if(Category::GameHistory, "terminated_at", "terminated_at IS NOT NULL"),
    table("alliance_wars", "Wars between alliances.")
        .personal(&["declaration_message", "attacker_orders", "defender_orders"])
        .not_exported("It belongs to the alliances. Your battles in it are in the export.")
        .erase(&[Erase::Kept("A record of two alliances.")])
        // Its battles go with it, so it waits for the last of them.
        .months_if(
            Category::GameHistory,
            "ended_at",
            "status = 'ended' AND NOT EXISTS (SELECT 1 FROM war_battles WHERE war_id = row_of.id)",
        )
        .codes(&["victory_condition", "end_reason"]),
    table("alliance_achievements", NOT_IN_USE)
        .codes(&["achievement_type", "achievement_name", "description"]),
    table("alliance_event_participation", NOT_IN_USE),
    table("alliance_events", NOT_IN_USE)
        .codes(&["event_type", "event_name", "description", "participating_alliance_ids", "objective_type", "reward_description", "status"]),
    table("alliance_leaderboard_snapshots", NOT_IN_USE).months(Category::Rankings, "snapshot_at")
        .codes(&["alliance_name", "alliance_tag"]),
    table("alliance_rank_permissions", "What each rank of an alliance may do."),
    table("alliance_ranking_history", "Daily places of alliances.").months(Category::Rankings, "taken_on"),
    table("alliance_research", NOT_IN_USE)
        .codes(&["research_name", "bonus_description"]),
    table("alliance_seeds", NOT_IN_USE)
        .codes(&["alliance_name", "alliance_tag", "alliance_type", "formation_strategy", "territory_systems", "specialization", "alliance_bonuses", "configuration"]),
    table("alliance_territories", NOT_IN_USE),
    table("shard_alliances", NOT_IN_USE)
        .codes(&["home_server_id", "member_servers", "metadata"]),
    table("territory_control_log", NOT_IN_USE).months(Category::GameHistory, "created_at")
        .codes(&["action"]),
    // --- Points, places and progress ---------------------------------------------------------
    table("player_scores", "Points and places.")
        .people(&["user_id"])
        .rows("scores", MINE, &["changed_xact"])
        .erase(&[Erase::Delete(MINE)])
        .account(),
    table("player_ranking_history", "Daily points and places.")
        .people(&["user_id"])
        .rows("rankingHistory", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Rankings, "taken_on"),
    table("player_leaderboard_snapshots", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["username"])
        .rows("oldRankings", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Rankings, "snapshot_at")
        .codes(&["alliance_tag"]),
    table("shard_leaderboard_snapshots", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldShardRankings", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Rankings, "created_at")
        .codes(&["period", "category", "server_id"]),
    table("shard_leaderboards", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldShardPlaces", MINE, &["metadata"])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["server_id", "category", "metadata"]),
    table("score_check_differences", "Points that a recount found wrong.")
        .people(&["user_id"])
        .rows("scoreCorrections", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .keep_with("score_checks")
        .codes(&["category"]),
    table("score_checks", "The daily recount of points.").months(Category::System, "finished_at")
        .codes(&["players"]),
    table("event_rule_periods", "Effective intervals for temporary gameplay settings.")
        .codes(&["event_id", "rule_overrides"]),
    table("scheduled_rate_periods", "Production multipliers in force at each player score threshold.")
        .people(&["user_id"])
        .codes(&["rule_overrides"])
        .rows("productionSchedule", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account(),
    table("timed_player_events", "Scheduled announcements and rewards for a universe or selected players.")
        .people(&["player_ids"])
        .held("SELECT unnest(row_of.player_ids)")
        .staff(&["created_by", "approved_by", "cancelled_by", "activation_staff"])
        .personal(&["title", "message"])
        .codes(&["rule_overrides", "activation_condition"])
        .rows("timedEvents", "$1 = ANY(player_ids) OR $1 IN (created_by,approved_by,cancelled_by) OR $1 = ANY(activation_staff)",
            &["player_ids", "created_by", "approved_by", "cancelled_by", "activation_staff"])
        // Never empty a targeted list. An empty array would open the reward to everyone.
        .erase(&[
            Erase::Delete("$1 = ANY(player_ids) AND cardinality(array_remove(player_ids,$1)) = 0"),
            Erase::Change("player_ids = array_remove(player_ids,$1)", "$1 = ANY(player_ids)"),
            Erase::Kept("Staff numbers on rewards remain for accountability and duplicate payment checks."),
        ])
        .months(Category::GameHistory, "ends_at"),
    table("player_events", "What counts for achievements.")
        .people(&["user_id"])
        .rows("progressEvents", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months_if(Category::GameHistory, "created_at", "processed_at IS NOT NULL")
        .codes(&["stat", "source"]),
    table("player_statistics", "Totals for achievements.")
        .people(&["user_id"])
        .rows("statistics", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["stat"]),
    table("user_achievements", "Achievements.")
        .people(&["user_id"])
        .rows("achievements", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["granted_by"]),
    table("user_badges", "Badges.")
        .people(&["user_id"])
        .query(
            "badges",
            "SELECT to_jsonb(held) || jsonb_build_object('code', badges.code, 'name', badges.name,
                                                         'description', badges.description)
             FROM user_badges AS held JOIN badges ON badges.id = held.badge_id
             WHERE held.user_id = $1 ORDER BY held.badge_id",
        )
        .erase(&[Erase::Delete(MINE)])
        .account(),
    table("user_rewards", "Rewards.")
        .people(&["user_id"])
        .query(
            "rewards",
            "SELECT to_jsonb(held) || jsonb_build_object('code', rewards.code, 'name', rewards.name,
                    'description', rewards.description, 'reward_type', rewards.reward_type,
                    'value', rewards.value)
             FROM user_rewards AS held JOIN rewards ON rewards.id = held.reward_id
             WHERE held.user_id = $1 ORDER BY held.reward_id",
        )
        .erase(&[Erase::Delete(MINE)])
        .account(),
    table("season_passes", "One-time season entry passes.")
        .people(&["user_id"])
        .rows("seasonPasses", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .keep_with("users"),
    table("ladder_entries", "Places in competitions.")
        .people(&["user_id"])
        .codes(&["reward_cosmetic"])
        .rows("ladderEntries", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .keep_with("ladders"),
    table("ladders", "Competitions.").months(Category::Rankings, "end_time")
        .staff(&["created_by", "approved_by"])
        .codes(&["code", "name", "description", "category", "basis", "rewards"]),
    table("hall_of_fame", "Winners of competitions.")
        .people(&["user_id"])
        .rows("hallOfFame", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["season"]),
    table("ranking_changes", "Tells the rankings to count again.")
        .sooner("The ranking job deletes them after a day."),
    table("achievements", "The list of achievements.")
        .codes(&["code", "name", "description", "category", "tier", "stat", "art", "translations"]),
    table("badges", "The list of badges.")
        .codes(&["code", "name", "description", "icon_url"]),
    table("rewards", "The list of rewards.")
        .codes(&["code", "name", "description", "reward_type", "effect"]),
    // --- Moderation, bans and anti-cheat ---------------------------------------------------------
    table("moderation_reports", "Who reported what.")
        .people(&["reporter_id"])
        .personal(&["note", "reported_text"])
        .held("SELECT accused_id FROM moderation_cases WHERE id = row_of.case_id
               UNION ALL SELECT row_of.reporter_id")
        // The reported text is the other player's.
        .rows("submittedReports", "reporter_id = $1", &["reported_text"])
        .erase(&[
            Erase::Change(
                "note = NULL, reported_text = NULL",
                "case_id IN (SELECT id FROM moderation_cases WHERE accused_id = $1)",
            ),
            Erase::Change("note = NULL", "reporter_id = $1"),
            Erase::Kept("The case of another player stays, by number only."),
        ])
        .keep_with("moderation_cases")
        .codes(&["reason"]),
    table("moderation_case_notes", "Notes of the staff on a case.")
        .staff(&["author_id"])
        .personal(&["note"])
        .held("SELECT accused_id FROM moderation_cases WHERE id = row_of.case_id")
        .not_exported("Internal notes of the staff. The decision and its reason are in the export.")
        .erase(&[Erase::Change(
            "note = '(erased account)'",
            "case_id IN (SELECT id FROM moderation_cases WHERE accused_id = $1)",
        )])
        .keep_with("moderation_cases"),
    table("moderation_case_openings", "Which staff looked at a case.")
        .staff(&["opened_by"])
        .held("SELECT accused_id FROM moderation_cases WHERE id = row_of.case_id")
        .not_exported(STAFF_ONLY)
        .erase(&[Erase::Kept(STAFF_ONLY)])
        .keep_with("moderation_cases"),
    table("antiabuse_opinions", "What a language model said about a finding.")
        .staff(&["requested_by"])
        .personal(&["opinion", "facts"])
        .held("SELECT accused_id FROM moderation_cases WHERE id = row_of.case_id")
        .query(
            "machineOpinions",
            "SELECT jsonb_build_object('asked_at', asked.requested_at, 'state', asked.state,
                                       'score', asked.score, 'opinion', asked.opinion)
             FROM antiabuse_opinions AS asked
             JOIN moderation_cases AS about ON about.id = asked.case_id
             WHERE about.accused_id = $1 AND about.status = 'closed' ORDER BY asked.id",
        )
        .erase(&[Erase::With("users")])
        .months(Category::Moderation, "requested_at")
        .codes(&["command_id", "provider", "model", "state", "error"]),
    table("antiabuse_findings", "What the checks against cheating found.")
        .people(&["user_id", "other_id"])
        .staff(&["judged_by", "ban_released_by"])
        .personal(&["evidence", "verdict_reason"])
        // Not the other account, and not what would teach how to avoid a check
        // while the case is open.
        .query(
            "cheatingFindings",
            "SELECT jsonb_build_object('rule', finding.rule_key, 'found_at', finding.found_at,
                                       'action', finding.action, 'verdict', finding.verdict,
                                       'trial', finding.is_trial)
             FROM antiabuse_findings AS finding
             LEFT JOIN moderation_cases AS about ON about.id = finding.case_id
             WHERE finding.user_id = $1 AND about.status IS DISTINCT FROM 'open'
             ORDER BY finding.id",
        )
        .erase(&[Erase::With("users")])
        .months_if(
            Category::Moderation,
            "found_at",
            "NOT EXISTS (SELECT 1 FROM moderation_cases
                         WHERE id = row_of.case_id AND status = 'open')",
        )
        .codes(&["rule_key", "action", "verdict"]),
    table("antiabuse_access", "Which networks and browsers an account uses, as daily digests.")
        .people(&["user_id"])
        .personal(&["network_digest", "device_digest"])
        .rows("accessDays", MINE, &["network_digest", "device_digest"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Moderation, "day"),
    table("antiabuse_passages", "What one account passed to another, by value, for the rules against pushing.")
        .people(&["from_id", "to_id"])
        // Who the other one was stays with the other one.
        .query(
            "passedOn",
            "SELECT jsonb_build_object('at', at, 'value', value, 'given_by_me', from_id = $1)
             FROM antiabuse_passages WHERE from_id = $1 OR to_id = $1 ORDER BY at",
        )
        .erase(&[Erase::Delete("from_id = $1 OR to_id = $1")])
        .months(Category::Moderation, "at")
        .codes(&["way", "battle_id"]),
    table("antiabuse_request_days", "How many orders an account gave on a day, and in which manner.")
        .people(&["user_id"])
        // What exactly tells a program from a person is not told to programs.
        .rows("orderDays", MINE, &["ordered", "opened", "prompt", "malformed"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Moderation, "day"),
    table("household_declarations", "Names of others in the same household.")
        .people(&["user_id"])
        .personal(&["declared_name"])
        .rows("householdDeclarations", MINE, &[])
        .erase(&[Erase::With("users")])
        .account(),
    table("ban_appeals", "Appeals against a ban.")
        .people(&["user_id"])
        .staff(&["decided_by"])
        .personal(&["appeal_text", "decision_reason"])
        .rows("banAppeals", MINE, &["decided_by"])
        .erase(&[
            Erase::Change("appeal_text = NULL", MINE),
            Erase::Change("decision_reason = '(erased account)'", "user_id = $1 AND decision_reason IS NOT NULL"),
            Erase::Kept("The course of a ban, without texts, to check the staff."),
        ])
        .months_if(Category::Moderation, "decided_at", "decided_at IS NOT NULL")
        .codes(&["status"]),
    table("account_suspensions", "Bans.")
        .people(&["user_id"])
        .staff(&["suspended_by", "lifted_by"])
        .personal(&["reason", "notes", "lift_reason", "evidence"])
        .rows("suspensions", MINE, &["suspended_by", "lifted_by", "notes"])
        .erase(&[
            Erase::Change(
                "reason = '(erased account)', notes = NULL, evidence = NULL,
                 lift_reason = CASE WHEN lift_reason IS NULL THEN NULL
                                    ELSE '(erased account)' END",
                MINE,
            ),
            Erase::Kept("When and by which rule an account was banned, to check the staff."),
        ])
        .months_if(
            Category::Moderation,
            "COALESCE(lifted_at, expires_at)",
            "NOT (is_active AND lifted_at IS NULL AND (expires_at IS NULL OR expires_at > now()))
             AND NOT EXISTS (SELECT 1 FROM ban_appeals WHERE ban_id = row_of.id AND status = 'open')",
        )
        .codes(&["rule_key", "ended_by"]),
    table("user_blocks", "Bans of older versions.")
        .people(&["user_id"])
        .staff(&["blocked_by", "unblocked_by"])
        .personal(&["reason", "unblock_reason", "notes"])
        .rows("accountBlocks", MINE, &["blocked_by", "unblocked_by", "notes"])
        .erase(&[Erase::Delete(MINE)])
        .months_if(
            Category::Moderation,
            "COALESCE(unblock_time, end_time, start_time)",
            "COALESCE(is_active, FALSE) = FALSE OR end_time < now()",
        )
        .codes(&["block_type", "appeal_status"]),
    table("moderation_cases", "Cases about players.")
        .people(&["accused_id"])
        .staff(&["assigned_to", "decided_by"])
        .personal(&["decision_reason"])
        .query(
            "casesAboutMe",
            "SELECT jsonb_build_object('id', id, 'about', subject_kind, 'opened_at', opened_at,
                    'closed_at', closed_at, 'decision', decision, 'reason', decision_reason)
             FROM moderation_cases WHERE accused_id = $1 AND status = 'closed' ORDER BY id",
        )
        .erase(&[
            Erase::Change(
                "decision_reason = '(erased account)'",
                "accused_id = $1 AND decision_reason IS NOT NULL",
            ),
            Erase::Kept("When a case was decided and how, to check the staff."),
        ])
        .months_if(Category::Moderation, "closed_at", "status = 'closed'")
        .codes(&["subject_kind", "subject_id", "status", "decision"]),
    table("handover_reviews", "Verified requests for a review of gameplay assets and consent withdrawals.")
        .people(&["owner_id", "recipient_id", "revoked_by"])
        .query("handoverReviews","SELECT to_jsonb(h) - ARRAY['owner_id','recipient_id','owner_epoch','recipient_epoch','revoked_by']
                || jsonb_build_object('sent',owner_id=$1,'withdrew',revoked_by=$1)
                FROM handover_reviews h WHERE $1 IN (owner_id,recipient_id) ORDER BY id")
        .erase(&[Erase::Delete("owner_id=$1 OR recipient_id=$1")])
        .account()
        .codes(&["case_id", "owner_epoch", "recipient_epoch"]),
    table("support_cases", "Private support requests, declarations and staff replies.")
        .people(&["user_id", "excluded_reviewers", "reviewed_by"])
        .personal(&["order_id", "full_name", "confirmation_email", "contract", "details", "response", "moderator_name", "related_case_id"])
        .rows("supportCases", MINE, &["excluded_reviewers", "reviewed_by"])
        .erase(&[
            Erase::Delete(MINE),
            Erase::Change(
                "moderator_name=CASE WHEN $1=ANY(excluded_reviewers) THEN '[removed]' ELSE moderator_name END,
                 excluded_reviewers=array_remove(excluded_reviewers,$1), reviewed_by=array_remove(reviewed_by,$1)",
                "$1=ANY(excluded_reviewers) OR $1=ANY(reviewed_by)",
            ),
        ])
        .account()
        .codes(&["category", "subject", "status"]),
    table("profile_daily_visits", "One counter increment per visitor and profile per UTC day.")
        .people(&["profile_id", "viewer_id"])
        .not_exported("Private deduplication keys. Only the aggregate belongs on the profile.")
        .erase(&[Erase::Delete("profile_id = $1 OR viewer_id = $1")])
        .sooner("The chat worker removes prior UTC days on its regular cleanup cycle."),
    table("player_relationships", "Player friendship requests, friendships and declarations of war.")
        .people(&["user_id", "other_id"])
        .rows("relationships", "user_id = $1 OR other_id = $1", &["user_public", "other_public"])
        .erase(&[Erase::Delete("user_id = $1 OR other_id = $1")])
        .account()
        .codes(&["state"]),
    table("player_blocks", "Whom a player does not want to hear from.")
        .people(&["user_id", "blocked_user_id"])
        .personal(&["reason"])
        .rows("blocks", MINE, &[])
        .erase(&[Erase::With("users")])
        .account()
        .codes(&["block_scope"]),
    table("admin_player_tags", NOT_IN_USE)
        .people(&["user_id"])
        .staff(&["added_by"])
        .personal(&["description", "metadata"])
        .rows("staffTags", MINE, &["added_by", "metadata"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Moderation, "added_at")
        .codes(&["tag_name", "tag_category", "tag_color"]),
    table("universe_antiabuse_rule_versions", "Local rules against cheating.").staff(&["changed_by"])
        .codes(&["rule_key", "mode", "action", "params", "reason"]),
    table("antiabuse_rule_versions", "The rules against cheating.").staff(&["changed_by"])
        .codes(&["rule_key", "mode", "action", "params", "reason"]),
    table("antiabuse_scan_state", "How far the checks have come.")
        .codes(&["stage"]),
    // --- Shop and payments ----------------------------------------------------------------------------
    table("shop_discount_uses", "Use of codes and sales.")
        .people(&["user_id"])
        .personal(&["answer"])
        .rows("discountUses", MINE, &["command_id"])
        .erase(&[
            Erase::With("users"),
            Erase::Kept("How often a code was used, without the player."),
        ])
        .months_if(Category::Financial, "created_at", "state <> 'reserved'")
        .codes(&["command_id", "state"]),
    table("payment_differences", "What did not match when payments were compared.")
        .staff(&["resolved_by"])
        .held("SELECT user_id FROM payment_orders WHERE id = row_of.order_id")
        .not_exported("Numbers of the payment provider for an order that is in the export.")
        .erase(&[Erase::Kept("A financial record, without name or address.")])
        .months(Category::Financial, "found_at")
        .codes(&["provider", "subject", "kind", "detail", "resolution"]),
    table("payment_events", "Notices of the payment provider.")
        .personal(&["notice"])
        .held("SELECT user_id FROM payment_orders WHERE id = row_of.order_id")
        .not_exported("Numbers of the payment provider for an order that is in the export.")
        .erase(&[Erase::Kept("A financial record. Notices are stored without name or address.")])
        .months(Category::Financial, "received_at")
        .codes(&["provider", "event_key", "outcome", "last_error"]),
    table("payment_refunds", "Refunds.")
        .staff(&["staff_id"])
        .personal(&["reason"])
        .held("SELECT user_id FROM payment_orders WHERE id = row_of.order_id")
        .query(
            "refunds",
            "SELECT to_jsonb(refund) - ARRAY['staff_id', 'last_error', 'attempts', 'next_attempt_at']
             FROM payment_refunds AS refund JOIN payment_orders ON payment_orders.id = refund.order_id
             WHERE payment_orders.user_id = $1 ORDER BY refund.id",
        )
        .erase(&[
            Erase::Change(
                "reason = '(erased account)'",
                "order_id IN (SELECT id FROM payment_orders WHERE user_id = $1)",
            ),
            Erase::Kept("A financial record, without name or address."),
        ])
        .months_if(Category::Financial, "created_at", "state <> 'requested'")
        .codes(&["state", "last_error"]),
    table("payment_gifts", "Delivery of a paid Dark Matter gift.")
        .people(&["recipient_id"])
        .personal(&["code_hash"])
        .held("SELECT user_id FROM payment_orders WHERE id = row_of.order_id")
        .query(
            "paymentGifts",
            "SELECT jsonb_build_object('mode', gift.mode, 'redeemedAt', gift.redeemed_at,
                     'role', CASE WHEN orders.user_id = $1 THEN 'buyer' ELSE 'recipient' END)
             FROM payment_gifts AS gift JOIN payment_orders AS orders ON orders.id = gift.order_id
             WHERE orders.user_id = $1 OR gift.recipient_id = $1 ORDER BY gift.order_id",
        )
        .erase(&[Erase::Kept("Financial delivery records follow the order. The code itself is never stored.")])
        .keep_with("payment_orders")
        .codes(&["mode"]),
    table("funding_payments", "Hosted donations and monthly game membership.")
        .people(&["user_id"])
        .rows("fundingPayments", MINE, &["command_id","checkout_id","customer_id","last_event","revision"])
        .erase(&[Erase::Kept("A financial record linked to the emptied account without names, email addresses or card details.")])
        .months_if(Category::Financial, "COALESCE(checked_at,created_at)", "closed OR (subscription_id IS NULL AND expires_at <= now())")
        .codes(&["reference","command_id","mode","kind","currency","checkout_id","customer_id","subscription_id","invoice_id","payment_id","last_event"]),
    table("payment_orders", "Orders of Dark Matter.")
        .people(&["user_id"])
        .staff(&["reviewed_by"])
        .rows("paymentOrders", MINE, &[
            "command_id", "reviewed_by", "review", "attention", "checkout_request", "checks",
            "next_check_at", "checked_at", "can_be_paid",
        ])
        .erase(&[
            Erase::Change("checkout_request = NULL", "user_id = $1 AND checkout_request IS NOT NULL"),
            Erase::Kept(
                "Accounting law. It holds what was sold, the price and the country, and \
                 the number of the emptied account.",
            ),
        ])
        .months_if(
            Category::Financial,
            "created_at",
            "status NOT IN ('created', 'pending') AND NOT can_be_paid
             AND NOT EXISTS (SELECT 1 FROM payment_refunds
                             WHERE order_id = row_of.id AND state = 'requested')",
        )
        .codes(&["reference", "shard_id", "command_id", "pack_code", "currency", "provider", "mode", "status", "review", "record", "checkout_request", "checkout_id", "payment_id", "attention", "country", "terms"]),
    table("dark_matter_ledger", "Every change of a player's Dark Matter.")
        .people(&["user_id"])
        .staff(&["staff_id"])
        .personal(&["reason"])
        .rows("darkMatterLedger", MINE, &["staff_id"])
        .erase(&[
            Erase::With("users"),
            Erase::Kept("A financial record, without texts."),
        ])
        .months(Category::Financial, "created_at")
        .codes(&["kind", "reference"]),
    table("premium_effects", "Bonuses that were bought.")
        .people(&["user_id"])
        .rows("premiumEffects", MINE, &[])
        .erase(&[Erase::With("users")])
        .months(Category::Financial, "ends_at")
        .codes(&["item_code", "effect_group", "effects"]),
    table("premium_gifts", "Gifts between players.")
        .people(&["sender_id", "recipient_id"])
        .query(
            "gifts",
            "SELECT to_jsonb(gift) - ARRAY['sender_id', 'recipient_id']
                    || jsonb_build_object('direction', CASE WHEN gift.sender_id = $1
                                                            THEN 'sent' ELSE 'received' END)
             FROM premium_gifts AS gift WHERE $1 IN (gift.sender_id, gift.recipient_id)
             ORDER BY gift.id",
        )
        .erase(&[Erase::With("users")])
        .keep_with("premium_purchases")
        .codes(&["state"]),
    table("premium_purchases", "Purchases with Dark Matter.")
        .people(&["user_id", "recipient_id"])
        .staff(&["refunded_by"])
        .personal(&["answer"])
        .rows("premiumPurchases", MINE, &["command_id", "answer", "refunded_by"])
        .erase(&[Erase::With("users")])
        .months_if(
            Category::Financial,
            "created_at",
            "NOT EXISTS (SELECT 1 FROM premium_gifts
                         WHERE purchase_id = row_of.id AND state = 'sent')
             AND NOT EXISTS (SELECT 1 FROM premium_effects
                             WHERE purchase_id = row_of.id AND ends_at > now())",
        )
        .codes(&["command_id", "item_code", "item"]),
    table("player_cosmetics", "Looks that the player owns.")
        .people(&["user_id"])
        .rows("cosmetics", MINE, &[])
        .erase(&[Erase::With("users")])
        .account()
        .codes(&["cosmetic_code", "kind", "source", "reference"]),
    table("matrix_claims", "Claimed levels of the Matrix event.")
        .people(&["user_id"])
        .rows("matrixClaims", MINE, &[])
        .erase(&[Erase::With("users")])
        .account()
        .codes(&["answer"]),
    table("matrix_progress", "Progress in the Matrix event.")
        .people(&["user_id"])
        .rows("matrixProgress", MINE, &[])
        .erase(&[Erase::With("users")])
        .account()
        .codes(&["source"]),
    table("promotion_attempts", "Code attempts, rate limiting and temporary shop code locks.")
        .people(&["user_id"])
        .rows("promotionAttempts", MINE, &[])
        .erase(&[Erase::With("users")])
        .months(Category::Security, "attempted_at"),
    table("ad_views_today", "Which advertisements a player saw today.")
        .people(&["user_id"])
        .rows("adViews", MINE, &[])
        .erase(&[Erase::With("users")])
        .sooner("The scheduler deletes them every day."),
    table("ad_views", "Which advertisements a player saw and clicked.")
        .people(&["user_id"])
        .rows("adViewsAndClicks", MINE, &[])
        .erase(&[Erase::With("users")])
        .sooner("The scheduler deletes them after 26 hours.")
        .codes(&["placement"]),
    table("shop_refunds", NOT_IN_USE)
        .people(&["user_id"])
        .staff(&["processed_by"])
        .personal(&["refund_reason"])
        .rows("oldRefunds", MINE, &["stripe_refund_id", "processed_by"])
        .erase(&[
            Erase::Change("refund_reason = NULL", MINE),
            Erase::Kept("A financial record, without name or address."),
        ])
        .months(Category::Financial, "requested_at")
        .codes(&["refund_type", "stripe_refund_id", "status"]),
    table("shop_promotion_uses", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldPromotionUses", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Financial, "used_at")
        .codes(&["purchase_id"]),
    table("shop_purchases_enhanced", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["ip_address", "user_agent", "device_type", "referrer"])
        .rows("enhancedPurchases", MINE, &["stripe_payment_intent_id", "stripe_charge_id"])
        .erase(&[
            Erase::Change(
                "ip_address = NULL, user_agent = NULL, device_type = NULL, referrer = NULL",
                MINE,
            ),
            Erase::Kept("A financial record, without name or address."),
        ])
        .months_if(
            Category::Financial,
            "created_at",
            "NOT EXISTS (SELECT 1 FROM shop_refunds WHERE purchase_id = row_of.id)",
        )
        .codes(&["item_type", "item_id", "currency", "payment_method", "stripe_payment_intent_id", "stripe_charge_id", "status"]),
    table("purchases", NOT_IN_USE)
        .people(&["user_id"])
        .rows("purchases", MINE, &["stripe_payment_intent_id"])
        .erase(&[Erase::Kept("A financial record, without name or address.")])
        .months(Category::Financial, "created_at")
        .codes(&["shop_item_id", "currency", "stripe_payment_intent_id", "status"]),
    table("shop_premium_subscriptions", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldSubscriptions", MINE, &["stripe_subscription_id", "stripe_customer_id"])
        .erase(&[Erase::Kept("A financial record, without name or address.")])
        .months(Category::Financial, "ended_at")
        .codes(&["subscription_tier", "features", "stripe_subscription_id", "stripe_customer_id", "status"]),
    table("shop_gifts", NOT_IN_USE)
        .people(&["sender_user_id", "recipient_user_id"])
        .personal(&["recipient_email", "personal_message", "gift_code"])
        .rows("oldGifts", "sender_user_id = $1", &["gift_code", "stripe_payment_id", "recipient_user_id", "recipient_email"])
        .erase(&[
            Erase::Change(
                "recipient_email = NULL, personal_message = NULL, gift_code = NULL",
                "$1 IN (sender_user_id, recipient_user_id)
                 OR lower(recipient_email) = (SELECT lower(email) FROM users WHERE id = $1)",
            ),
            Erase::Kept("A financial record, without name or address."),
        ])
        .months(Category::Financial, "purchased_at")
        .codes(&["item_type", "item_id", "status", "stripe_payment_id"]),
    table("shop_recommendations", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldRecommendations", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::System, "created_at")
        .codes(&["item_type", "item_id", "recommendation_reason"]),
    table("shop_user_analytics", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["preferred_items", "recommendations"])
        .rows("oldShopProfile", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["favorite_category"]),
    table("shop_security_logs", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["event_description", "ip_address", "user_agent", "metadata"])
        .rows("oldShopSecurity", MINE, &["metadata"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "created_at")
        .codes(&["event_type", "severity", "action_taken"]),
    table("premium_feature_usage", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldFeatureUsage", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["feature_name"]),
    table("user_cosmetics", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldCosmetics", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["source"]),
    table("matrix_theme_progress", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["custom_color_scheme"])
        .rows("oldMatrixProgress", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["special_effects_enabled", "achievement_unlocks"]),
    table("active_perks", NOT_IN_USE)
        .people(&["user_id"])
        .rows("oldPerks", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["type", "perk_type"]),
    table("payment_limits", "Limits for purchases.")
        .codes(&["currency"]),
    table("payment_pack_prices", "Prices.")
        .codes(&["pack_code", "currency"]),
    table("payment_packs", "What is for sale.")
        .codes(&["code"]),
    table("payment_reconciliations", "That payments were compared.")
        .codes(&["provider"]),
    table("payment_reports", "Imported lists of the payment provider.").staff(&["staff_id"])
        .codes(&["provider", "name"]),
    table("payment_settings", "Who sells, and for how long financial records are kept.").staff(&["updated_by"])
        .codes(&["seller_name", "seller_address", "seller_contact", "seller_tax_id", "allowed_countries", "terms_version"]),
    table("premium_items", "What Dark Matter buys.")
        .codes(&["code", "category", "effect_group", "effects"]),
    table("promotion_codes", "Discount codes.").staff(&["created_by"])
        .codes(&["code", "kind", "area", "currency", "items", "reward_code", "description", "max_uses_per_player"]),
    table("promotion_settings", "Limits for codes.").codes(&["new_account_days"]),
    table("shop_sales", "Sales.").staff(&["created_by"])
        .codes(&["target_kind", "target_code", "currency"]),
    table("shop_bundles", NOT_IN_USE)
        .codes(&["bundle_code", "name", "description", "bundle_type", "items", "banner_image_url"]),
    table("shop_cosmetic_categories", NOT_IN_USE)
        .codes(&["name", "description", "icon_url"]),
    table("shop_cosmetic_items", NOT_IN_USE)
        .codes(&["item_code", "name", "description", "item_type", "target_entity", "rarity", "preview_image_url", "preview_video_url", "css_class", "effect_data"]),
    table("shop_flash_sales", NOT_IN_USE)
        .codes(&["item_id", "item_type"]),
    table("shop_item_analytics", NOT_IN_USE)
        .codes(&["item_type", "item_id"]),
    table("shop_promotions", NOT_IN_USE)
        .codes(&["promo_code", "name", "description", "promotion_type", "applicable_items", "max_uses_per_user", "banner_image_url"]),
    table("shop_revenue_analytics", NOT_IN_USE)
        .codes(&["most_popular_item", "revenue_by_category"]),
    table("cosmetic_sales", "Total sales per universe and cosmetic, without players.")
        .codes(&["item_code"]),
    table("cosmetics", "The list of looks.")
        .codes(&["code", "kind", "rarity", "name", "description", "style", "target"]),
    table("matrix_levels", "The levels of the Matrix event.")
        .codes(&["cosmetic_code", "booster_code"]),
    table("matrix_sources", "What gives points in the Matrix event.")
        .codes(&["source"]),
    table("ad_campaigns", "Advertisements.")
        .codes(&["name", "placements", "pages", "languages", "text_language", "title", "body", "action", "link_url", "link_host", "image_text", "frame_url", "frame_host"]),
    table("ad_consent_texts", "What players agreed to for advertisements.")
        .codes(&["networks"]),
    table("ad_counts", "How often an advertisement was shown, without players.")
        .codes(&["placement"]),
    table("ad_images", "Pictures of advertisements.").staff(&["created_by"])
        .codes(&["content_type", "content"]),
    table("ad_networks", "Advertising companies.")
        .codes(&["name", "privacy_url", "hosts"]),
    table("ad_placements", "Places for advertisements.")
        .codes(&["code"]),
    table("ad_settings", "Settings for advertisements.").staff(&["updated_by"])
        .codes(&["link_hosts"]),
    // --- Assistants, analytics, staff --------------------------------------------------------------------
    table("mcp_commands", "What an assistant did for the player.")
        .people(&["user_id"])
        .personal(&["arguments", "answer", "client"])
        .rows("assistantCommands", MINE, &["fingerprint", "call_id"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Assistants, "created_at")
        .codes(&["command_id", "tool", "fingerprint", "state"]),
    table("mcp_approvals", "What an assistant of the staff asked for.")
        .staff(&["user_id", "decided_by"])
        .personal(&["client_address", "arguments", "answer", "client"])
        .not_exported("Work of the staff, with data of other players.")
        .erase(&[Erase::Kept(
            "Proof of what staff did, for the period of the staff log.",
        )])
        .months(Category::StaffAudit, "created_at")
        .codes(&["tool", "permission", "command_id", "status", "decision_reason", "outcome", "target_shard_id", "change_id", "approver_universe_id"]),
    table("staff_grants", "Dark Matter that staff gave or want to give, and who approved it.")
        .people(&["player_id"])
        .staff(&["requested_by", "decided_by"])
        .personal(&["reason", "decision_reason", "change"])
        .query(
            "darkMatterFromStaff",
            "SELECT to_jsonb(given) - ARRAY['requested_by', 'decided_by', 'reason',
                                             'decision_reason', 'change', 'permission']
             FROM staff_grants AS given WHERE player_id = $1 ORDER BY id",
        )
        .erase(&[
            // What still waits is needed to refuse it, and holds numbers only.
            Erase::Change(
                "reason = '(erased account)',
                 decision_reason = CASE WHEN decision_reason IS NOT NULL
                                        THEN '(erased account)' END,
                 change = CASE WHEN status = 'waiting' THEN change
                               WHEN change IS NOT NULL THEN '{}'::JSONB END",
                "player_id = $1",
            ),
            Erase::Kept("Proof of what staff did, without texts, for the period of the staff log."),
        ])
        .months(Category::StaffAudit, "created_at")
        .codes(&["action", "permission", "status"]),
    table("staff_prices", "Which prices and rewards a member of staff set, so that they gain nothing from them.")
        .people(&["staff_id"])
        .rows("pricesSetAsStaff", "staff_id = $1", &[])
        .erase(&[Erase::Delete("staff_id = $1")])
        .account()
        .codes(&["kind", "thing"]),
    table("mcp_change_receipts", "What came of a request of an assistant about another database.")
        .staff(&["requested_by", "approved_by"])
        .personal(&["answer"])
        .not_exported("Work of the staff, with data of other players.")
        .erase(&[Erase::Kept(
            "Proof of what staff did, for the period of the staff log.",
        )])
        .months(Category::StaffAudit, "created_at")
        .codes(&["change_id", "home_shard_id", "approval_id", "tool", "outcome"]),
    table("mcp_calls", "What a program did with the access a player gave it.")
        .people(&["user_id"])
        .personal(&["arguments", "client"])
        .rows("assistantCalls", MINE, &["policy_version", "rule_id"])
        .erase(&[
            Erase::With("users"),
            Erase::Kept("Calls of staff tools are part of the record of the staff's actions."),
        ])
        .months(Category::Assistants, "occurred_at")
        .codes(&["server", "tool", "decision", "reason", "rule_id", "result"]),
    table("mcp_refresh_tokens", "Keeps the access of a program alive.")
        .personal(&["secret_digest"])
        .held("SELECT user_id FROM mcp_tokens WHERE id = row_of.token_id")
        .not_exported("Digests of keys. The export would hand them to whoever reads it.")
        .erase(&[Erase::With("mcp_tokens")])
        .keep_with("mcp_tokens"),
    table("mcp_connections", "Which program holds an access.")
        .personal(&["code_digest", "redirect_uri"])
        .held("SELECT user_id FROM mcp_tokens WHERE id = row_of.token_id")
        .query(
            "assistantConnections",
            "SELECT jsonb_build_object('token', link.token_id, 'program', mcp_clients.name,
                                       'resource', link.resource)
             FROM mcp_connections AS link
             JOIN mcp_tokens ON mcp_tokens.id = link.token_id
             JOIN mcp_clients ON mcp_clients.client_id = link.client_id
             WHERE mcp_tokens.user_id = $1 ORDER BY link.token_id",
        )
        .erase(&[Erase::With("mcp_tokens")])
        .keep_with("mcp_tokens")
        .codes(&["client_id", "resource", "code_challenge"]),
    table("mcp_tokens", "Access that a player gave to a program.")
        .people(&["user_id"])
        .personal(&["name", "secret_digest", "last_client"])
        .rows("assistantTokens", MINE, &["secret_digest"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Assistants, "COALESCE(revoked_at, expires_at)")
        .codes(&["server", "scopes"]),
    table("mcp_clients", "Programs that asked for access.")
        .sooner("The MCP server deletes those that have ended.")
        .codes(&["client_id", "name", "redirect_uris"]),
    table("mcp_policy_versions", "The rules for assistants.")
        .staff(&["created_by"])
        .clear(Category::StaffAudit, "created_at", "created_by IS NOT NULL", "created_by = NULL")
        .codes(&["document", "reason"]),
    table("analytics_pseudonyms", "The link between a player and their usage statistics.")
        .people(&["user_id"])
        .personal(&["key", "pseudonym"])
        .rows("analyticsNumber", MINE, &["key", "pseudonym"])
        .erase(&[Erase::BuiltIn("The key is deleted, and the events are detached.")])
        .account(),
    table("analytics_events", "Which pages and features are used, with consent.")
        .people(&["user_id"])
        .personal(&["pseudonym", "event_properties", "user_agent", "ip_address", "session_id"])
        .held("SELECT user_id FROM analytics_pseudonyms WHERE pseudonym = row_of.pseudonym")
        .query(
            "analyticsEvents",
            "SELECT jsonb_build_object('event', event.event_type,
                                       'properties', event.event_properties,
                                       'at', event.created_at)
             FROM analytics_events AS event
             JOIN analytics_pseudonyms AS person ON person.pseudonym = event.pseudonym
             WHERE person.user_id = $1 ORDER BY event.id",
        )
        .erase(&[Erase::BuiltIn("Detached: nobody can tell any more whose they were.")])
        .months(Category::Analytics, "created_at")
        .codes(&["event_type", "event_id"]),
    table("analytics_daily_usage", "Totals of a day, without players.")
        .codes(&["event_type", "unique_users"]),
    table("analytics_page_counts", "Daily page totals by universe, without players.")
        .codes(&["page"]),
    table("staff_audit_log", "What staff did.")
        .people(&["actor_user_id"])
        .personal(&["target_id", "reason", "before_state", "after_state", "client_address"])
        .held("SELECT row_of.actor_user_id
               UNION ALL SELECT CASE WHEN row_of.target_type = 'player'
                                      AND row_of.target_id ~ '^[0-9]{1,9}$'
                                     THEN row_of.target_id::INTEGER END")
        // What was done to the player, and what a member of staff did, without
        // the data of others.
        .query(
            "staffActions",
            "SELECT jsonb_build_object('at', occurred_at, 'action', action, 'result', result,
                        'role', CASE WHEN actor_user_id = $1 THEN 'by me' ELSE 'about me' END)
                    || CASE WHEN actor_user_id = $1
                            THEN jsonb_build_object('address', client_address)
                            ELSE jsonb_build_object('reason', reason) END
             FROM staff_audit_log
             WHERE actor_user_id = $1 OR (target_type = 'player' AND target_id = $1::INTEGER::TEXT)
             ORDER BY id",
        )
        .erase(&[Erase::Kept(
            "Proof of what staff did, which nobody may change. It ends after its period.",
        )])
        .months(Category::StaffAudit, "occurred_at")
        .codes(&["source", "actor_roles", "action", "target_type", "result", "refusal", "request_id"]),
    table("staff_refusal_counts", "Refused requests of staff in the current hour.")
        .people(&["actor_user_id"])
        .personal(&["client_address"])
        .rows("staffRefusals", "actor_user_id = $1", &[])
        .erase(&[Erase::Delete("actor_user_id = $1")])
        .sooner("The scheduler moves them to the audit log every hour.")
        .codes(&["source", "route", "refusal"]),
    table("staff_chat_channels", "Universe staff rooms, visible to authorized staff only.")
        .staff(&["creator_id"])
        .codes(&["name", "scope_id", "command_id"]),
    table("staff_chat_lines", "Internal conversations between staff in one universe.")
        .people(&["user_id"])
        .personal(&["text"])
        .not_exported(STAFF_ONLY)
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Chat, "sent_at")
        .codes(&["scope_id", "channel_id", "command_id"]),
    table("staff_commands", "Keeps a repeated request of staff from acting twice.")
        .people(&["actor_user_id"])
        .personal(&["answer"])
        .rows("staffRequests", "actor_user_id = $1", &["fingerprint", "answer", "command_id"])
        .erase(&[Erase::Delete("actor_user_id = $1")])
        .sooner("The scheduler deletes them after 30 days.")
        .codes(&["command_id", "action", "fingerprint"]),
    table("staff_role_grants", "Who has which staff role.")
        .people(&["user_id"])
        .staff(&["granted_by"])
        .personal(&["reason"])
        .rows("staffRoles", MINE, &["granted_by"])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["provider"]),
    table("staff_views", "That staff looked at an account as the player sees it.")
        .people(&["user_id"])
        .staff(&["staff_id"])
        .personal(&["reason"])
        .rows(
            "staffViews",
            MINE,
            &["staff_id", "staff_session_id", "staff_home_shard_id", "code_digest", "view_id"],
        )
        .erase(&[Erase::Change("reason = '(erased account)'", MINE), Erase::Kept(STAFF_ONLY)])
        .months(Category::StaffAudit, "started_at")
        .codes(&["view_id", "staff_session_id", "staff_home_shard_id", "code_digest"]),
    table("staff_security_settings", "Rules for staff sessions.")
        .codes(&["allowed_networks"]),
    table("admin_audit_logs", "Actions of staff in older versions.")
        .people(&["admin_id", "admin_user_id"])
        .personal(&[
            "admin_username", "target_id", "target_identifier", "action_details", "before_state",
            "after_state", "ip_address", "user_agent", "error_message", "old_values",
            "new_values", "details",
        ])
        .held("SELECT unnest(ARRAY[row_of.admin_id, row_of.admin_user_id])
               UNION ALL SELECT CASE WHEN lower(COALESCE(row_of.target_type, '')) IN (
                    'user', 'users', 'account', 'user_account', 'user-account', 'user account',
                    'account_user') THEN row_of.target_id END")
        .query(
            "adminAudit",
            "SELECT jsonb_build_object('id', id, 'action_type', action_type,
                    'action_category', action_category, 'target_type', target_type,
                    'timestamp', timestamp, 'severity', severity, 'success', success,
                    'role', CASE WHEN admin_id = $1 THEN 'by me' ELSE 'about me' END)
             FROM admin_audit_logs
             WHERE admin_id = $1 OR (target_id = $1 AND lower(COALESCE(target_type, '')) IN (
                    'user', 'users', 'account', 'user_account', 'user-account', 'user account',
                    'account_user'))
             ORDER BY id",
        )
        .erase(&[Erase::BuiltIn(
            "The database takes the person out when the account is emptied (step 256).",
        )])
        .months(Category::StaffAudit, "timestamp")
        .codes(&["action_type", "action_category", "target_type", "severity", "permission_changes", "action", "resource_type", "resource_id"]),
    table("admin_audit_log", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["details"])
        .rows("oldAdminAudit", MINE, &["details"])
        .erase(&[Erase::BuiltIn(
            "The database deletes them when the account is emptied (step 256).",
        )])
        .months(Category::StaffAudit, "created_at")
        .codes(&["action"]),
    table("admin_notifications", NOT_IN_USE)
        .staff(&["target_admin_ids", "read_by", "acknowledged_by"])
        .personal(&["message", "data"])
        .not_exported("Notices to the staff of older versions.")
        .erase(&[Erase::Change(
            "target_admin_ids = array_remove(target_admin_ids, $1),
             read_by = array_remove(read_by, $1),
             acknowledged_by = array_remove(acknowledged_by, $1)",
            "$1 = ANY (target_admin_ids) OR $1 = ANY (read_by) OR $1 = ANY (acknowledged_by)",
        )])
        .months(Category::StaffAudit, "created_at")
        .codes(&["notification_type", "priority", "title", "target_admin_level", "action_url"]),
    table("admin_users", NOT_IN_USE)
        .people(&["user_id"])
        .staff(&["created_by"])
        .personal(&["two_factor_secret", "ip_whitelist", "notes"])
        .rows("oldAdminAccount", MINE, &["two_factor_secret", "notes", "created_by"])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["admin_level", "permissions"]),
    table("admin_settings", NOT_IN_USE).staff(&["modified_by"])
        .codes(&["setting_key", "setting_value", "setting_category", "description", "data_type", "previous_value"]),
    table("admin_site_address", "Where the admin site is.")
        .codes(&["slug"]),
    table("config_cache", NOT_IN_USE)
        .codes(&["cache_key", "cache_value"]),
    table("config_categories", "Groups of settings.")
        .codes(&["category_id", "category_name", "display_name", "description"]),
    table("config_change_history", "Changes of settings.")
        .staff(&["changed_by", "rolled_back_by"])
        .clear(
            Category::StaffAudit,
            "applied_at",
            "changed_by IS NOT NULL OR rolled_back_by IS NOT NULL",
            "changed_by = NULL, rolled_back_by = NULL",
        )
        .codes(&["change_id", "old_value", "new_value", "change_reason", "change_kind"]),
    table("config_locks", "Settings that are being changed.").staff(&["locked_by"])
        .codes(&["lock_id", "lock_reason"]),
    table("config_parameters", "Settings.")
        .codes(&["parameter_id", "parameter_key", "parameter_name", "description", "data_type", "current_value", "default_value", "validation_rules"]),
    table("config_templates", NOT_IN_USE).staff(&["created_by"])
        .codes(&["template_id", "template_name", "description", "template_data"]),
    table("permissions", "What staff can be allowed to do.")
        .codes(&["name", "description"]),
    table("role_permissions", "What each staff role may do."),
    table("roles", "Staff roles.")
        .codes(&["name", "description"]),
    table("game_events", "Events in the game.").staff(&["created_by"])
        .codes(&["event_type", "event_name", "event_description", "event_data", "recurrence_pattern", "target_scope", "target_ids", "visibility", "rewards", "conditions"]),
    table("game_settings", NOT_IN_USE)
        .codes(&["key", "value"]),
    table("status_incidents", "Faults on the status page.")
        .staff(&["created_by"])
        .personal(&["created_by_username"])
        .not_exported(STAFF_ONLY)
        .erase(&[Erase::Change("created_by_username = 'deleted'", "created_by = $1")])
        .months_if(Category::StaffAudit, "end_time", "end_time IS NOT NULL")
        .codes(&["title", "description", "status", "severity", "affected_components"]),
    table("status_maintenance_windows", "Planned maintenance on the status page.")
        .staff(&["created_by"])
        .personal(&["created_by_username"])
        .not_exported(STAFF_ONLY)
        .erase(&[Erase::Change("created_by_username = 'deleted'", "created_by = $1")])
        .months(Category::StaffAudit, "end_time")
        .codes(&["name", "description"]),
    // --- Bots ------------------------------------------------------------------------------------------------
    table("bot_turns", "What a bot did and why.")
        .people(&["user_id"])
        .not_exported("No person is behind a bot.")
        .erase(&[Erase::Delete(MINE)])
        .sooner("The bot service deletes them after some days.")
        .codes(&["kind", "action_key", "action", "why", "before_id", "state", "detail"]),
    table("bots", "Players that a program plays.")
        .people(&["user_id"])
        .staff(&["created_by"])
        .not_exported("No person is behind a bot.")
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["personality", "state", "last_error", "capabilities"]),
    table("bot_targets", NOT_IN_USE)
        .people(&["target_user_id"])
        .not_exported("What a bot thinks of a planet.")
        .erase(&[Erase::Delete("target_user_id = $1")])
        .months(Category::GameHistory, "created_at")
        .codes(&["espionage_data"]),
    table("bot_profiles", NOT_IN_USE)
        .people(&["user_id"])
        .not_exported("No person is behind a bot.")
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["personality_type", "preferred_ship_type", "fleet_size_preference", "alliance_behavior", "current_strategy"]),
    table("generated_bots", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["bot_name"])
        .not_exported("No person is behind a bot.")
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["bot_personality", "skill_level", "alliance_id", "alliance_role"]),
    table("bot_actions_log", NOT_IN_USE).months(Category::GameHistory, "created_at")
        .codes(&["action_type", "action_details", "decision_factors", "resources_spent", "resources_gained"]),
    table("bot_decision_queue", NOT_IN_USE).months(Category::GameHistory, "created_at")
        .codes(&["decision_type", "context_data", "result"]),
    table("bot_generation_templates", NOT_IN_USE)
        .codes(&["template_name", "bot_personality", "skill_level", "resource_focus", "building_priority", "research_priority", "fleet_composition", "preferred_ship_types", "configuration"]),
    table("bot_stats", NOT_IN_USE).months(Category::GameHistory, "created_at"),
    // --- The game itself --------------------------------------------------------------------------------------
    table("moons", "Moons.")
        .people(&["user_id"])
        .personal(&["name"])
        .rows("moons", MINE, &["visual_seed"])
        .erase(&[
            Erase::Change("name = 'Erased moon ' || id::TEXT", MINE),
            Erase::Kept("Part of the map, under the number of the emptied account."),
        ])
        .account(),
    table("planets", "Planets with buildings, ships and resources.")
        .people(&["user_id"])
        .personal(&["name", "icon_url", "banner_url", "admin_flags"])
        .rows("planets", MINE, &["admin_flags", "visual_seed", "merge_id", "storage_due", "storage_bands"])
        .erase(&[
            Erase::Change(
                "name = 'Erased planet ' || id::TEXT, icon_url = NULL, banner_url = NULL,
                 admin_flags = NULL",
                MINE,
            ),
            Erase::Kept("Part of the map, under the number of the emptied account."),
        ])
        .account()
        .codes(&["planet_type", "special_status", "visual_version", "visual_archetype", "production_percentages"]),
    table("research", "Levels of research.")
        .people(&["user_id"])
        .rows("research", MINE, &[])
        .erase(&[Erase::Kept("Numbers of the game, under the number of the emptied account.")])
        .account(),
    table("theme_preferences", "Appearance, notification bell, browser notifications, chat, message privacy and staff badge preferences.")
        .people(&["user_id"])
        .personal(&["custom_css", "keyboard_keys", "browser_notifications", "sidebar_items"])
        .rows("themePreferences", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["theme_key", "theme_mode", "page_header", "motion", "backdrop", "chat_position", "dm_privacy", "staff_badge_places", "staff_badge_style", "review_mode", "sidebar_mode"]),
    table("live_events","What open pages are told at once.")
        .people(&["user_id"])
        .personal(&["payload"])
        .not_exported("Copies of what the export already has, for some minutes.")
        .erase(&[Erase::Delete(MINE)])
        .sooner("The realtime service deletes them after some minutes.")
        .codes(&["chat_channel_id", "chat_line_id", "event_type"]),
    table("live_event_horizons", "How far the realtime service has come.")
        .sooner("The realtime service deletes them after some minutes."),
    table("scheduled_tasks", "Work that waits.")
        .personal(&["payload"])
        .not_exported("Work of the server that names things by number.")
        .erase(&[Erase::Delete("payload ->> 'userId' = $1::INTEGER::TEXT")])
        .months_if(Category::System, "created_at", "status NOT IN ('pending', 'running')")
        .codes(&["task_type", "status", "task_key", "last_error", "lease_owner"]),
    table("planet_images", "Drawn planets. The picture depends on the planet only, not on its owner.")
        .codes(&["image", "archetype", "phase", "last_error", "content"]),
    table("debris_fields", "Debris."),
    table("legacy_debris_fields_quarantine", NOT_IN_USE)
        .codes(&["legacy_id", "quarantine_reason"]),
    table("planet_resources", NOT_IN_USE)
        .people(&["discovered_by"])
        .rows("discoveries", "discovered_by = $1", &[])
        .erase(&[Erase::Change("discovered_by = NULL", "discovered_by = $1")])
        .account()
        .codes(&["rare_material_type"]),
    table("player_placements", NOT_IN_USE)
        .people(&["user_id"])
        .rows("placement", MINE, &[])
        .erase(&[Erase::Delete(MINE)])
        .account()
        .codes(&["placement_strategy", "player_level_at_placement", "player_experience_at_placement", "preferred_playstyle", "alliance_id"]),
    table("player_placement_rules", NOT_IN_USE)
        .codes(&["rule_name", "player_level_min", "player_level_max", "preferred_galaxy_types", "preferred_sector_tiers", "strategy", "min_distance_from_players", "configuration"]),
    table("production_rate_changes", "Changes of the speed of production.")
        .codes(&["rate"]),
    table("ship_components", NOT_IN_USE)
        .codes(&["component_type", "component_name", "component_subtype", "quality_grade", "source_ship_type", "required_tech", "bonus_stats", "description"]),
    table("galaxy_seeds", NOT_IN_USE)
        .codes(&["galaxy_name", "galaxy_type", "max_players_per_galaxy", "current_players"]),
    table("sector_configurations", NOT_IN_USE)
        .codes(&["sector_name"]),
    table("resource_distribution_patterns", NOT_IN_USE)
        .codes(&["pattern_name", "pattern_type", "resource_type", "configuration"]),
    table("universes", "Universes.")
        .codes(&["name", "state", "announcement", "announcement_history", "player_notices", "play_hours", "play_history", "maintenance_notice", "landing_notice", "description", "signup_announcement", "game_settings"]),
    table("universe_invitations", "Limited invitations for joining a universe. No recipient is recorded.")
        .codes(&["token_hash", "max_uses", "uses", "revoked"]),
    table("universe_changes", "Changes of a universe by staff.")
        .staff(&["actor_user_id"])
        .months(Category::StaffAudit, "changed_at")
        .codes(&["action", "actor_universe_id", "before_value", "after_value"]),
    table("universe_merges", "Merges of universes.").staff(&["actor_user_id"])
        .codes(&["source_id", "target_id", "actor_universe_id", "plan", "moved_rows", "totals", "phase", "cancel_reason", "last_error", "notices", "resume_states"]),
    table("universe_seeds", NOT_IN_USE).staff(&["created_by"])
        .codes(&["universe_name", "universe_type", "max_players", "current_players", "difficulty_curve", "configuration", "registration_status", "closure_reason", "speed_progression_type", "speed_schedule", "building_speed_schedule", "research_speed_schedule", "base_storage_ration", "base_production_ration", "end_of_universe_type", "end_of_universe_announcement", "announcement", "announcement_type"]),
    table("universe_analytics", NOT_IN_USE).months(Category::System, "created_at")
        .codes(&["total_active_players", "new_players_24h", "churned_players_24h", "average_player_resources", "daily_active_users", "peak_concurrent_users"]),
    table("universe_maintenance_tasks", NOT_IN_USE)
        .codes(&["task_name", "task_type", "last_result", "last_error", "trigger_conditions", "action_parameters"]),
    table("theme_activations", NOT_IN_USE)
        .staff(&["activated_by"])
        .personal(&["ip_address", "user_agent", "activation_reason"])
        .not_exported(STAFF_ONLY)
        .erase(&[Erase::Change(
            "ip_address = NULL, user_agent = NULL, activation_reason = NULL",
            "activated_by = $1",
        )])
        .months(Category::StaffAudit, "created_at")
        .codes(&["activation_type", "error_logs"]),
    table("theme_assets", NOT_IN_USE)
        .codes(&["asset_key", "asset_type", "file_path", "file_url", "mime_type", "dimensions", "usage_context", "display_position", "load_strategy"]),
    table("theme_configurations", NOT_IN_USE)
        .codes(&["config_key", "config_value", "config_type", "display_name", "description", "category", "default_value", "validation_rules"]),
    table("theme_schedules", NOT_IN_USE).staff(&["created_by"])
        .codes(&["schedule_name", "recurrence_pattern", "recurrence_data", "min_server_version", "transition_type"]),
    table("themes", "Themes of older versions.").staff(&["created_by", "updated_by"])
        .codes(&["theme_key", "name", "description", "category", "primary_color", "secondary_color", "accent_color", "background_color", "text_color", "visual_effects", "sound_effects", "animations", "decorations", "css_variables", "custom_css"]),
    // --- Directory and servers ----------------------------------------------------------------------------------
    table("directory_accounts", "Which universe a name and an address belong to.")
        .people(&["user_id"])
        .personal(&["username_normalized", "email_hmac"])
        .rows("directoryEntry", MINE, &["email_hmac", "reservation"])
        // Also an entry from before the directory got a database of its own.
        .erase(&[
            Erase::Delete(MINE),
            Erase::BuiltIn("The directory follows the account: the emptied name replaces the name."),
        ])
        .account()
        .codes(&["reservation"]),
    table("directory_email_claims", "An address that is being confirmed.")
        .people(&["user_id"])
        .personal(&["email_hmac"])
        .rows("directoryAddressClaims", MINE, &["email_hmac"])
        .erase(&[Erase::Delete(MINE), Erase::BuiltIn("The directory follows the account.")])
        .sooner("Each sign-up deletes those that have ended.")
        .codes(&["purpose"]),
    table("directory_sync_queue", "Accounts that the directory has to read again.")
        .people(&["user_id"])
        .not_exported("Work of the server that names the account by number.")
        .erase(&[Erase::Kept("It takes the emptied account to the directory and is then deleted.")])
        .sooner("Deleted as soon as the directory has read the account.")
        .codes(&["last_error"]),
    table("directory_identity", "Which directory this is.")
        .codes(&["directory_id", "email_key_check"]),
    table("directory_shards", "The databases.")
        .codes(&["shard_id", "state"]),
    table("directory_universes", "Where each universe is.")
        .codes(&["move_id", "shard_id"]),
    table("shard_registration", "Which database this is.")
        .codes(&["shard_id", "directory_id"]),
    table("shard_routing_meta", NOT_IN_USE),
    table("shard_alerts", NOT_IN_USE).months(Category::System, "created_at")
        .codes(&["alert_id", "server_id", "alert_type", "severity", "message", "metadata"]),
    table("shard_chat_channels", NOT_IN_USE)
        .codes(&["channel_name", "channel_type", "server_id", "metadata"]),
    table("shard_events", NOT_IN_USE).months(Category::System, "created_at")
        .codes(&["event_id", "event_type", "source_server_id", "target_servers", "event_data", "status", "metadata"]),
    table("shard_market_prices", NOT_IN_USE).months(Category::System, "timestamp")
        .codes(&["resource_type", "server_id", "period"]),
    table("shard_monitoring", NOT_IN_USE).months(Category::System, "timestamp")
        .codes(&["server_id", "metric_type", "status", "metadata"]),
    table("shard_players", NOT_IN_USE)
        .people(&["user_id"])
        .personal(&["session_id", "metadata"])
        .rows("oldShardSessions", MINE, &["session_id", "metadata"])
        .erase(&[Erase::Delete(MINE)])
        .months(Category::Security, "last_active")
        .codes(&["server_id", "preferred_region"]),
    table("shard_routing_rules", NOT_IN_USE)
        .codes(&["rule_name", "rule_type", "conditions", "target_servers", "metadata"]),
    table("shard_scaling_config", NOT_IN_USE)
        .codes(&["config_name", "server_type", "metadata"]),
    table("shard_scaling_events", NOT_IN_USE).months(Category::System, "started_at")
        .codes(&["event_type", "server_type", "trigger_reason", "affected_players", "status", "metadata"]),
    table("shard_servers", NOT_IN_USE)
        .codes(&["server_id", "server_name", "server_type", "region", "host_address", "status", "metadata", "endpoint"]),
    table("server_monitoring", NOT_IN_USE).months(Category::System, "timestamp")
        .codes(&["metric_type", "metric_name", "metric_unit", "server_instance", "metadata"]),
    table("system_logs", NOT_IN_USE)
        .personal(&["message", "metadata"])
        .not_exported("Technical records of older versions without account numbers.")
        .erase(&[Erase::Delete(
            "position(lower((SELECT username FROM users WHERE id = $1)) IN lower(message)) > 0
             OR position(lower((SELECT email FROM users WHERE id = $1)) IN lower(message)) > 0",
        )])
        .months(Category::System, "created_at")
        .codes(&["level"]),
    table("universus_schema_migration_attempts", "Updates of the database.")
        .codes(&["runner_id", "filename", "checksum_sha256", "status", "error_message"]),
    table("universus_schema_migration_runs", "Updates of the database.")
        .codes(&["runner_id", "host", "status", "error_message"]),
    table("universus_schema_migrations", "Updates of the database.")
        .codes(&["filename", "checksum_sha256", "runner_id"]),
    // --- The account ------------------------------------------------------------------------------------------------
    table("users", "The account.")
        .people(&["id", "season_owner_id"])
        .personal(&[
            "username", "commander_class", "bio", "profile_flag", "email", "password_hash", "prize_proof_hash", "admin_notes", "admin_flags", "last_ip",
            "helpbot_requests", "universe_feed_seen", "lobby_universe_id",
            "country_code", "preferred_currency", "referral_source", "locked_reason", "deletion_reason",
            "last_login_ip", "ban_reason", "phone_number", "privacy_subject_hmac", "language",
        ])
        .query(
            "profile",
            "SELECT jsonb_build_object(
                'id', id, 'universeId', universe_id, 'username', username, 'bio', bio, 'profileFlag', profile_flag, 'email', email,
                'honorPoints', honor_points, 'profileViews', profile_views, 'viewVisibility', profile_view_visibility, 'showRelationships', show_relationships,
                'phoneNumber', phone_number, 'language', language, 'badgeVisibility', badge_visibility, 'createdAt', created_at,
                'lastLogin', COALESCE(last_login_at, last_login), 'lastAddress',
                COALESCE(last_login_ip, last_ip), 'countryCode', country_code, 'preferredCurrency', preferred_currency, 'lobbyUniverseId', lobby_universe_id,
                'referralSource', referral_source, 'accountStatus', account_status,
                'emailVerified', email_verified, 'emailVerifiedAt', email_verified_at,
                'emailLoginEnabled', email_login_enabled,
                'helpbotRequestsUnix', helpbot_requests, 'universeFeedSeen', universe_feed_seen,
                'phoneVerified', phone_verified, 'phoneVerifiedAt', phone_verified_at,
                'verificationDueAt', verification_due_at,
                'verificationWarnedAt', verification_warned_at,
                'allianceId', alliance_id, 'commanderClass', commander_class, 'darkMatter', dark_matter,
                'vacationMode', vacation_mode, 'vacationStartedAt', vacation_started_at,
                'banned', is_banned, 'banReason', ban_reason, 'bannedAt', banned_at,
                'privacyRestricted', privacy_restriction_active,
                'erasurePending', privacy_erasure_pending)
             FROM users WHERE id = $1",
        )
        .erase(&[
            Erase::BuiltIn("Emptied: name, address, phone number and password are replaced."),
            Erase::Kept(
                "An empty account keeps the number, so that the records of others stay whole.",
            ),
        ])
        .account()
        .codes(&["account_status", "registration_review", "badge_visibility", "profile_view_visibility"]),
    // SH2
    table("service_leases", "Which instance does a job.").codes(&["name", "holder"]),
    table("worker_heartbeats", "Which instances run.").months(Category::System, "seen_at").codes(&["service", "instance"]),
    table("directory_id_blocks", "Numbers given to each shard.").codes(&["table_name", "shard_id"]),
    table("universe_move_exceptions", "How a move treats a table.").codes(&["table_name", "kind", "condition"]),
    table("universe_departures", "Universes that left this shard.").codes(&["move_id", "target_shard_id"]),
    table("shard_moves", "Moves of universes.")
        .staff(&["requested_by"])
        .clear(Category::StaffAudit, "requested_at", "requested_by IS NOT NULL", "requested_by = NULL")
        .codes(&["source_shard_id", "target_shard_id", "phase", "state_before", "tables", "last_error"]),
    table("shard_migration_runs", "Schema changes on shards.")
        .staff(&["requested_by"])
        .clear(Category::StaffAudit, "requested_at", "requested_by IS NOT NULL", "requested_by = NULL")
        .codes(&["shard_id", "state", "last_applied", "error"]),
    table("shard_status", "The last measurement of a shard.").codes(&["shard_id", "report"]),
];
