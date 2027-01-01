//! Universe defaults are live references. A key is present even when explicitly
//! pinned to the current global value, and disappears on reset.
use serde_json::{json, Value};

use super::{
    change_database_error, load_balance_for, read_effective_settings, Database, SettingChange,
    SettingChangeError, SettingRow, SettingRule, Transaction,
};
use crate::StaffError;

// Geometry defines which coordinates exist across the shard. All other
// balance rules are resolved for the universe that owns the action.
fn keys() -> Vec<&'static str> {
    super::BALANCE_KEYS
        .iter()
        .copied()
        .filter(|key| !key.starts_with("universe."))
        .chain(super::RELOCATION_KEYS)
        .chain([
            "vacation.enabled",
            "gameplay.galaxy_shape",
            "gameplay.player_classes",
            "gameplay.alliance_classes",
            "gameplay.auctioneer",
            "flex_shop.officers",
            "flex_shop.boosters",
            "flex_shop.packs",
            "flex_shop.min_days",
            "flex_shop.max_days",
            "flex_shop.short_premium",
            "flex_shop.pack_min",
            "flex_shop.pack_max",
            "flex_shop.pack_premium",
            "flex_shop.common",
            "flex_shop.rare",
            "flex_shop.epic",
            "flex_shop.legendary",
            "fair_play.handover_enabled",
            "fair_play.handover_cooldown_days",
            "fair_play.handover_recipient_days",
            "fair_play.bash_enabled",
            "fair_play.bash_observe_only",
            "fair_play.bash_limit",
            "fair_play.bash_window_hours",
            "fair_play.bash_per_player",
            "fair_play.bash_exempt_wars",
            "fair_play.bash_exempt_inactive",
            "fair_play.bash_inactive_days",
            "fair_play.bash_exempt_bots",
            "fair_play.bash_count_recalls",
            "fair_play.bash_count_defender_wins",
            "fair_play.transfer_enabled",
            "fair_play.transfer_observe_only",
            "fair_play.transfer_push_limit",
            "fair_play.transfer_pull_limit",
            "fair_play.transfer_return_hours",
            "fair_play.transfer_loan_limit",
            "fair_play.transfer_weekly_limit",
            "fair_play.transfer_embargo_hours",
            "fair_play.transfer_crystal_percent",
            "fair_play.transfer_deuterium_percent",
            "fair_play.transfer_alliance_exempt",
            "fair_play.sitting_enabled",
            "fair_play.sitting_hours",
            "fair_play.sitting_cooldown_days",
            "fair_play.sitting_vacation",
            "fair_play.sitting_deploy",
            "fair_play.language",
            "fair_play.language_report_only",
            "fair_play.language_min_words",
            "fair_play.exceptions",
            "fair_play.code",
        ])
        .chain([
            crate::account_age::TRADE,
            crate::account_age::CHAT,
            crate::account_age::ATTACK,
            "notifications.default_preset",
            "notifications.browser_enabled",
            "notifications.browser_preview_allowed",
            "notifications.browser_prompt_enabled",
            "notifications.browser_min_priority",
            "notifications.browser_min_cooldown_seconds",
            "alliance.creation_cost",
            "alliance.max_members",
            "alliance.treasury_daily_deposit",
            "alliance.treasury_daily_withdrawal",
            "marketplace.fee_percent",
            "marketplace.listing_duration_hours",
            "marketplace.max_ratio_factor",
            "marketplace.max_open_listings",
            "marketplace.listings_per_hour",
            "bots.enabled",
            "bots.in_leaderboard",
            "bots.attacks_on_one_player_per_day",
            "bots.raids_by_player_per_day",
            "bots.raids_per_bot_per_day",
            "chat.blocked_words",
            "chat.filter_action",
            "chat.auto_scroll_enabled",
            "chat.auto_scroll_default",
            "chat.floating_enabled",
            "chat.floating_default",
            "chat.floating_position",
            "chat.floating_unread",
            "navigation.quick_start_enabled",
            "navigation.quick_start_automatic",
            "navigation.keyboard_enabled",
            "navigation.sidebar_enabled",
            "navigation.keyboard_keys",
            "navigation.notification_popup_enabled",
            "navigation.notification_popup_default",
            "gameplay.paid_boosts",
            "gameplay.multiplier_schedule",
            "gameplay.precise_queue_timing",
            "gameplay.queue_interval_ms",
            "combat.noob_protection_hours",
            "combat.noob_protection_extended_points",
            "combat.noob_protection_extended_multiplier",
            "combat.noob_protection_inactive_days",
            "combat.noob_protection_espionage",
            "combat.honor_enabled",
            "combat.honor_ratio",
            "combat.honor_cap",
            "combat.bandit_threshold",
            "gameplay.scrap_enabled",
            "gameplay.scrap_percent",
            "gameplay.achievement_points_multiplier",
            "gameplay.season_prize_transfers_enabled",
            "gameplay.helpbot_enabled",
            "gameplay.helpbot_questions_per_hour",
            "gameplay.helpbot_max_chars",
            "gameplay.gift_code_days",
            "gameplay.daily_reward_enabled",
            "gameplay.daily_reward_dm",
            "gameplay.daily_bonus_dm",
            "gameplay.daily_bonus_dates",
            "buildings.queue_forecasts",
            "buildings.order_end_time",
            "buildings.compare_forecasts",
            "buildings.forecast_notice",
            "buildings.confirm_queue_payment",
        ])
        .collect()
}

/// Only balance rules read through the event-aware resolver can be scheduled.
/// Geometry and the coupled diameter bounds stay permanent. One isolated
/// event ending must never invalidate a second ongoing event.
pub fn event_eligible(key: &str) -> bool {
    (super::BALANCE_KEYS.contains(&key)
        && !key.starts_with("universe.")
        && !matches!(
            key,
            "fleet.expedition_outcomes"
                | "moon.min_diameter"
                | "moon.max_diameter"
                | "moon.base_diameter"
        ))
        || matches!(
            key,
            "gameplay.achievement_points_multiplier"
                | "alliance.creation_cost"
                | "alliance.max_members"
                | "alliance.treasury_daily_deposit"
                | "alliance.treasury_daily_withdrawal"
                | "marketplace.fee_percent"
                | "marketplace.listing_duration_hours"
                | "marketplace.max_ratio_factor"
                | "marketplace.max_open_listings"
                | "marketplace.listings_per_hour"
        )
}

/// Serialize scheduling against global/scoped edits and season publication.
/// Stopping an event still needs its category permissions, but remains possible
/// even after a later change to a setting's bounds or eligibility.
pub(crate) async fn validate_event_rules(
    transaction: &Transaction<'_>,
    id: i64,
    rules: &Value,
    validate_values: bool,
) -> Result<(Value, Vec<String>), StaffError> {
    let rules = rules.as_object().ok_or(StaffError::Invalid("input"))?;
    if rules.is_empty() {
        return Ok((json!({}), Vec::new()));
    }
    if rules.len() > 32 {
        return Err(StaffError::Invalid("input"));
    }
    transaction
        .query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended('universus:settings', 0))",
            &[],
        )
        .await?;
    let world = transaction
        .query_opt(
            "SELECT season_id IS NOT NULL FROM universes WHERE id=$1 FOR UPDATE",
            &[&id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    if validate_values && world.get::<_, bool>(0) {
        return Err(StaffError::Conflict("season_rules_locked"));
    }
    let names: Vec<_> = rules.keys().collect();
    let rows=transaction.query(
        "SELECT parameter_key, category_name, data_type, min_value::text AS min_value, max_value::text AS max_value,
                COALESCE((validation_rules->>'integer')::boolean,FALSE) AS is_integer,
                COALESCE(is_editable,TRUE) AND NOT is_secret AND retired_at IS NULL AS editable
         FROM config_parameters JOIN config_categories USING (category_id)
         WHERE parameter_key = ANY($1)", &[&names]).await?;
    if rows.len() != rules.len() {
        return Err(StaffError::Invalid("setting_not_scoped"));
    }
    let mut normalized = json!({});
    let mut categories = Vec::new();
    for row in rows {
        let key: &str = row.get("parameter_key");
        categories.push(row.get("category_name"));
        if !validate_values {
            continue;
        }
        if !event_eligible(key)
            || !row.get::<_, bool>("editable")
            || !matches!(row.get::<_, &str>("data_type"), "boolean" | "number")
        {
            return Err(StaffError::Invalid("setting_not_scoped"));
        }
        let raw = rules[key]
            .as_str()
            .ok_or(StaffError::Invalid("value_not_accepted"))?;
        let accepted = SettingRule::from_row(&row)
            .and_then(|rule| rule.accept(raw))
            .map_err(SettingChangeError::Invalid)?;
        normalized[key] = Value::String(accepted);
    }
    if validate_values {
        let rows = transaction
            .query(
                super::BALANCE_SETTINGS,
                &[&super::BALANCE_KEYS, &Some(id), &None::<i32>],
            )
            .await?;
        let mut values = std::collections::BTreeMap::new();
        for row in rows {
            let key: String = row.get("parameter_key");
            let value = normalized[&key]
                .as_str()
                .unwrap_or_else(|| row.get::<_, &str>("base_value"));
            let accepted = SettingRule::from_row(&row)
                .and_then(|rule| rule.accept(value))
                .map_err(SettingChangeError::Invalid)?;
            values.insert(key, accepted);
        }
        super::BalanceValues(values)
            .build(0)
            .map_err(|_| StaffError::Invalid("value_not_accepted"))?;
    }
    Ok((normalized, categories))
}

impl Database {
    /// As in the platform editor, except the default is the live platform value.
    pub async fn universe_settings(&self, id: i64) -> Result<Vec<SettingRow>, SettingChangeError> {
        let client = self.pool.get().await.map_err(change_database_error)?;
        let (_, mut rows) = read_effective_settings(&**client, None, None, Some(id), false).await?;
        let allowed = keys();
        rows.retain(|row| row.is_editable && !row.is_secret && allowed.contains(&row.key.as_str()));
        Ok(rows)
    }

    /// The player's public values including the rules of their own universe.
    pub async fn public_settings_for(
        &self,
        id: i64,
    ) -> Result<(i64, Vec<SettingRow>), SettingChangeError> {
        let client = self.pool.get().await.map_err(change_database_error)?;
        let (revision, mut rows) =
            read_effective_settings(&**client, None, None, Some(id), true).await?;
        rows.retain(|row| row.is_public && !row.is_secret);
        Ok((revision, rows))
    }
}

/// Keep scoped saves in the same writer order as global saves. Audit only the
/// affected overrides. A null before/after value means the key is inherited.
pub(crate) async fn apply_universe_setting(
    transaction: &Transaction<'_>,
    id: i64,
    category: Option<&str>,
    key: Option<&str>,
    change: SettingChange<'_>,
) -> Result<(Value, Value), StaffError> {
    transaction
        .query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended('universus:settings', 0))",
            &[],
        )
        .await?;
    let world = transaction
        .query_opt(
            "SELECT game_settings, season_id IS NOT NULL FROM universes WHERE id = $1 FOR UPDATE",
            &[&id],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    let mut local: Value = world.get(0);
    let rows = transaction.query(
        "SELECT parameter_key, data_type, min_value::TEXT AS min_value, max_value::TEXT AS max_value,
                COALESCE((validation_rules->>'integer')::BOOLEAN, FALSE) AS is_integer
         FROM config_parameters AS setting JOIN config_categories AS category USING (category_id)
         WHERE setting.parameter_key = ANY($1) AND NOT setting.is_secret
           AND COALESCE(setting.is_editable, TRUE) AND setting.retired_at IS NULL
           AND ($2::TEXT IS NULL OR category.category_name = $2)
           AND ($3::TEXT IS NULL OR setting.parameter_key = $3)",
        &[&keys(),&category,&key]).await?;
    if rows.is_empty() {
        return Err(StaffError::Invalid("setting_not_scoped"));
    }
    let mut before = json!({});
    let mut after = json!({});
    for row in &rows {
        let name: &str = row.get("parameter_key");
        if world.get::<_, bool>(1)
            && (matches!(
                name,
                "gameplay.paid_boosts" | "gameplay.multiplier_schedule"
            ) || super::BALANCE_KEYS.contains(&name))
        {
            return Err(StaffError::Conflict("season_rules_locked"));
        }
        let previous = local[name].clone();
        match change {
            SettingChange::Set(value) => {
                let normalized = SettingRule::from_row(row)
                    .and_then(|rule| rule.accept(value))
                    .map_err(SettingChangeError::Invalid)?;
                if name == "gameplay.galaxy_shape"
                    && !super::GALAXY_SHAPES.contains(&normalized.as_str())
                {
                    return Err(StaffError::Invalid("value_not_accepted"));
                }
                if name == "chat.floating_position"
                    && !crate::CHAT_POSITIONS.contains(&normalized.as_str())
                {
                    return Err(StaffError::Invalid("value_not_accepted"));
                }
                local[name] = Value::String(normalized);
            }
            SettingChange::Reset => {
                local
                    .as_object_mut()
                    .ok_or(StaffError::Invalid("invalid_settings"))?
                    .remove(name);
            }
        }
        if previous != local[name] {
            before[name] = previous;
            after[name] = local[name].clone();
        }
    }
    if before == after {
        return Err(StaffError::Conflict("no_change"));
    }
    transaction.execute(
        "UPDATE universes SET game_settings = $2, game_settings_revision = game_settings_revision + 1
         WHERE id = $1", &[&id, &local],
    ).await?;
    if after
        .as_object()
        .is_some_and(|obj| obj.keys().any(|k| k.starts_with("flex_shop.")))
        && !transaction
            .query_one("SELECT valid_flex_settings()", &[])
            .await?
            .get::<_, bool>(0)
    {
        return Err(StaffError::Invalid("value_not_accepted"));
    }
    load_balance_for(transaction, Some(id))
        .await
        .map_err(|error| match error {
            super::SettingsError::Database(cause) => StaffError::Database(cause),
            super::SettingsError::Invalid(_) => StaffError::Invalid("value_not_accepted"),
        })?;
    Ok((before, after))
}
