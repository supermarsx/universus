-- A computer account may reinvest its own expedition finds. All outflows
-- reduce this allowance. Opening balances, staff credits, refunds and paid
-- credits never increase it, even on a mixed balance.
CREATE OR REPLACE FUNCTION bot_shop_allowance(player INTEGER)
RETURNS BIGINT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT GREATEST(0, LEAST(
        account.dark_matter::BIGINT,
        CASE WHEN jsonb_typeof(bot.capabilities->'daily_shop_budget') = 'number'
               AND (bot.capabilities->>'daily_shop_budget') ~ '^([0-9]{1,6}|1000000)$'
             THEN (bot.capabilities->>'daily_shop_budget')::BIGINT
             ELSE 0 END,
        COALESCE((SELECT SUM(entry.amount)::BIGINT FROM dark_matter_ledger entry
                  WHERE entry.user_id=account.id AND (entry.kind='expedition' OR entry.amount<0)),0)
    ))
    FROM bots bot JOIN users account ON account.id=bot.user_id
    JOIN universes world ON world.id=account.universe_id
    WHERE bot.user_id=player AND account.is_bot AND bot.state='active'
      AND bot.capabilities @> '{"shop":true}' AND account.email_verified
      AND NOT account.is_banned AND NOT account.vacation_mode
      AND NOT account.privacy_restriction_active AND NOT account.privacy_erasure_pending
      AND account.privacy_erased_at IS NULL AND account.deleted_at IS NULL
      AND account.account_status='active' AND NOT COALESCE(account.is_locked,FALSE)
      AND world.state='online' AND NOT world.bots_paused
      AND (world.launch_at IS NULL OR world.launch_at <= statement_timestamp())
      AND COALESCE(world.game_settings->>'bots.enabled','true')='true'
      AND EXISTS (SELECT 1 FROM config_parameters WHERE parameter_key='bots.enabled'
                  AND retired_at IS NULL AND current_value='true')
      AND EXISTS (SELECT 1 FROM config_parameters WHERE parameter_key='auth.require_2fa_for_purchases'
                  AND retired_at IS NULL AND current_value='false')
      AND NOT EXISTS (SELECT 1 FROM premium_purchases p WHERE p.user_id=player
                      AND p.created_at>statement_timestamp()-INTERVAL '24 hours')
$$;

-- A single planned purchase consumes the same rolling allowance regardless
-- of category. A cosmetics-only universe still permits profile purchases.
CREATE OR REPLACE FUNCTION check_bot_shop_purchase() RETURNS trigger
LANGUAGE plpgsql SET search_path = public, pg_temp AS $$
DECLARE
    world_id BIGINT;
BEGIN
    SELECT universe_id INTO world_id FROM users WHERE id=NEW.user_id AND is_bot FOR NO KEY UPDATE;
    IF NOT FOUND THEN
        RETURN NEW;
    END IF;
    IF NEW.recipient_id IS NOT NULL OR NEW.planet_id IS NOT NULL
       OR NEW.price <= 0 OR NEW.price > COALESCE(bot_shop_allowance(NEW.user_id),0)
       OR NOT EXISTS (
            SELECT 1 FROM bot_turns plan
            WHERE plan.user_id=NEW.user_id AND plan.state='planned' AND plan.kind='shop'
              AND plan.created_at > statement_timestamp()-INTERVAL '1 minute'
              AND NEW.command_id='bot-' || plan.user_id || '-' || plan.turn || '-shop'
              AND plan.action->'universeId'=to_jsonb(world_id)
              AND plan.action->>'itemCode'=NEW.item_code
              AND plan.action->'price'=to_jsonb(NEW.price)
              AND CASE WHEN NEW.item->>'category'='cosmetic' THEN EXISTS (
                  SELECT 1 FROM cosmetics c
                  CROSS JOIN LATERAL cosmetic_edition(NEW.user_id,c.code,c.rarity) edition
                  WHERE c.code=NEW.item_code AND c.active AND c.rarity='common'
                    AND c.stock_limit IS NULL AND edition.cap=0
                    AND c.price=NEW.price AND NEW.regular_price=NEW.price
                    AND c.kind=plan.action->>'cosmeticKind' AND c.kind=NEW.item->>'kind'
                    AND ((c.kind='avatar' AND bot_society_enabled(NEW.user_id,'avatar'))
                      OR (c.kind='badge' AND matrix_shop_badge(c.code)
                          AND bot_society_enabled(NEW.user_id,'badges')))
              ) ELSE EXISTS (
                  SELECT 1 FROM premium_items item
                  WHERE item.code=NEW.item_code AND item.active
                    AND NOT (plan.action ? 'cosmeticKind')
                    AND item.category IN ('booster','officer') AND item.category=NEW.item->>'category'
                    AND paid_item_allowed(paid_boosts_policy(world_id),item.category)
                    AND NOT EXISTS (SELECT 1 FROM premium_effects active
                        WHERE active.user_id=NEW.user_id AND active.effect_group=item.effect_group
                          AND active.ends_at>statement_timestamp())
              ) END
       )
    THEN
        RAISE EXCEPTION 'This bot may not make that purchase'
            USING ERRCODE='check_violation', CONSTRAINT='no_bots';
    END IF;
    RETURN NEW;
END $$;
