-- The retention job looks for the oldest rows of each table. Without an index
-- on the time each batch would read the whole table.

CREATE INDEX IF NOT EXISTS idx_notifications_time ON notifications (created_at);
CREATE INDEX IF NOT EXISTS idx_combat_reports_time ON combat_reports (fought_at);
CREATE INDEX IF NOT EXISTS idx_espionage_reports_time ON espionage_reports (created_at);
CREATE INDEX IF NOT EXISTS idx_missile_attacks_time ON missile_attacks (launched_at);
CREATE INDEX IF NOT EXISTS idx_auth_sessions_expiry ON auth_sessions (expires_at);
CREATE INDEX IF NOT EXISTS idx_fleets_ended ON fleets (terminal_at)
    WHERE terminal_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_fleet_mission_events_time ON fleet_mission_events (occurred_at);
CREATE INDEX IF NOT EXISTS idx_construction_queue_ended ON construction_queue (end_time);
CREATE INDEX IF NOT EXISTS idx_research_queue_ended ON research_queue (end_time);
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_ended ON shipyard_queue (end_time);
CREATE INDEX IF NOT EXISTS idx_market_listings_time ON market_listings (created_at);
CREATE INDEX IF NOT EXISTS idx_phalanx_scans_time ON phalanx_scans (scanned_at);
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_entries_time ON alliance_treasury_entries (created_at);
CREATE INDEX IF NOT EXISTS idx_alliance_history_time ON alliance_history (created_at);
CREATE INDEX IF NOT EXISTS idx_player_ranking_history_day ON player_ranking_history (taken_on);
CREATE INDEX IF NOT EXISTS idx_alliance_ranking_history_day ON alliance_ranking_history (taken_on);
CREATE INDEX IF NOT EXISTS idx_security_audit_logs_time ON security_audit_logs (created_at);
CREATE INDEX IF NOT EXISTS idx_admin_audit_logs_time ON admin_audit_logs (timestamp);
CREATE INDEX IF NOT EXISTS idx_communication_outbox_time ON communication_outbox (created_at);
CREATE INDEX IF NOT EXISTS idx_dark_matter_ledger_time ON dark_matter_ledger (created_at);
CREATE INDEX IF NOT EXISTS idx_messages_missile_attack_any ON messages (missile_attack_id)
    WHERE missile_attack_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_moderation_cases_closed ON moderation_cases (closed_at);
CREATE INDEX IF NOT EXISTS idx_player_events_time ON player_events (created_at);
CREATE INDEX IF NOT EXISTS idx_live_events_time ON live_events (created_at);
