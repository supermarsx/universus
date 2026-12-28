//! An optional, self-only purchase. The shop supplies the same offers, prices,
//! active effects and authentication policy a player sees.
use adapter_provider_bot::Personality;
use platform_db::{
    BotPlan, BotTurn, Database, PremiumCategory, PremiumPurchaseInput, PremiumShopView,
};
use serde_json::json;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    code: String,
    price: i32,
    universe_id: i64,
}

impl Choice {
    pub(crate) fn plan(&self) -> BotPlan {
        BotPlan {
            kind: "shop",
            key: format!("shop:{}", self.code),
            action: json!({"itemCode":self.code, "price":self.price,"universeId":self.universe_id}),
            why: "reinvest_finds",
        }
    }

    pub(crate) async fn act(&self, database: &Database, turn: &BotTurn) -> Result<(), String> {
        if self.universe_id != turn.universe_id
            || !turn.capabilities.shop
            || i64::from(self.price) > turn.capabilities.daily_shop_budget
        {
            return Err("Shop spending disabled or over budget".into());
        }
        let order = PremiumPurchaseInput {
            command_id: format!("{}-shop", turn.command_id()),
            item_code: self.code.clone(),
            price: self.price,
            planet_id: None,
            gift_to: None,
        };
        database
            .buy_premium_item(turn.user_id, &order)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

pub(crate) async fn consider(
    database: &Database,
    turn: &BotTurn,
) -> Result<Option<Choice>, String> {
    if !turn.capabilities.shop
        || turn.capabilities.daily_shop_budget <= 0
        || turn.removing
        || turn.is_asleep()
    {
        return Ok(None);
    }
    let allowance = database
        .bot_shop_allowance(turn)
        .await?
        .min(turn.capabilities.daily_shop_budget);
    if allowance <= 0 {
        return Ok(None);
    }
    let shop = database
        .premium_shop(turn.user_id)
        .await
        .map_err(|error| error.to_string())?;
    Ok(choose(
        &shop,
        allowance,
        turn.profile.personality,
        turn.universe_id,
    ))
}

fn choose(
    shop: &PremiumShopView,
    allowance: i64,
    personality: Personality,
    universe_id: i64,
) -> Option<Choice> {
    if shop.requires_two_factor || shop.needs_two_factor {
        return None;
    }
    let budget = allowance.min(i64::from(shop.balance));
    // Prefer a fitting effect, then the least costly offer for it. Never buy
    // packs, gifts, extensions or multiple products from the same group.
    let groups = match personality {
        Personality::Miner | Personality::Trader => {
            ["production", "geologist", "building", "research"]
        }
        Personality::Explorer => ["research", "technocrat", "production", "building"],
        Personality::Aggressive => ["fleet_speed", "admiral", "production", "research"],
        Personality::Defensive => ["building", "engineer", "production", "research"],
        Personality::Balanced => ["production", "building", "research", "commander"],
    };
    shop.items
        .iter()
        .filter_map(|item| {
            let group = item.group.as_deref()?;
            let priority = groups.iter().position(|v| *v == group)?;
            let permitted = matches!(
                (shop.paid_boosts.as_str(), item.category),
                ("all" | "no_packs" | "boosters", PremiumCategory::Booster)
                    | ("all" | "no_packs" | "officers", PremiumCategory::Officer)
            );
            if !permitted
                || !item.active
                || item.price <= 0
                || i64::from(item.price) > budget
                || item.duration_hours.unwrap_or(0) <= 0
                || !item.effects.values().any(|effect| *effect > 0.0)
                || shop.effects.iter().any(|effect| effect.group == group)
            {
                return None;
            }
            Some((priority, item.price, &item.code))
        })
        .min()
        .map(|(_, price, code)| Choice {
            code: code.clone(),
            price,
            universe_id,
        })
}

#[cfg(test)]
#[path = "../../platform-db/tests/bot_support/mod.rs"]
mod bot_support;

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn only_planned_self_purchases_spend_expedition_finds() {
        let yard = super::bot_support::Yard::create().await;
        let bot = yard.bots(1, Some("miner"), 5).await[0];
        yard.run("UPDATE config_parameters SET current_value='true' WHERE parameter_key='bots.enabled';
                  UPDATE config_parameters SET current_value='false' WHERE parameter_key='auth.require_2fa_for_purchases';
                  UPDATE bots SET capabilities='{\"shop\":true,\"daily_shop_budget\":500}'").await;
        let db = &yard.database;
        let turn = db.claim_bot_turn().await.unwrap().unwrap();
        assert_eq!(turn.user_id, bot);
        let credit = |kind: &str, amount: i32| {
            format!(
            "INSERT INTO dark_matter_ledger(user_id,kind,amount,reference) VALUES({bot},'{kind}',{amount},'fixture-{kind}')"
        )
        };
        yard.run(&credit("staff_adjustment", 10000)).await;
        assert!(consider(db, &turn).await.unwrap().is_none());
        yard.run(&credit("expedition", 1500)).await;
        assert_eq!(db.bot_shop_allowance(&turn).await.unwrap(), 500);
        yard.run("UPDATE config_parameters SET current_value='true' WHERE parameter_key='auth.require_2fa_for_purchases'").await;
        assert!(consider(db, &turn).await.unwrap().is_none());
        yard.run("UPDATE config_parameters SET current_value='false' WHERE parameter_key='auth.require_2fa_for_purchases'").await;
        let choice = consider(db, &turn).await.unwrap().unwrap();
        assert_eq!(choice.code, "booster-production-bronze");
        assert!(choice.act(db, &turn).await.is_err());
        assert!(db.plan_bot_turn(&turn, &choice.plan()).await.unwrap());
        yard.run("UPDATE universes SET game_settings=game_settings || '{\"gameplay.paid_boosts\":\"none\"}'::jsonb WHERE id=1").await;
        assert!(choice.act(db, &turn).await.is_err());
        yard.run(
            "UPDATE universes SET game_settings=game_settings - 'gameplay.paid_boosts' WHERE id=1",
        )
        .await;
        choice.act(db, &turn).await.unwrap();
        choice.act(db, &turn).await.unwrap();
        db.close_bot_turn(&turn, None).await.unwrap();
        assert_eq!(
            yard.number("SELECT COUNT(*) FROM premium_purchases").await,
            1
        );
        assert_eq!(yard.number("SELECT COUNT(*) FROM premium_effects").await, 1);
        assert_eq!(yard.number("SELECT COUNT(*) FROM payment_orders").await, 0);
        assert_eq!(yard.number("SELECT COUNT(*) FROM premium_gifts").await, 0);
        assert_eq!(
            yard.number_of(format!("SELECT COALESCE(bot_shop_allowance({bot}),0)"))
                .await,
            0
        );
        assert_eq!(yard.number_of(format!("SELECT SUM(amount)::BIGINT FROM dark_matter_ledger WHERE user_id={bot} AND kind='shop'")).await,-500);
        turn.finish(None).await.unwrap();
    }

    use super::*;
    use platform_db::{PremiumEffectRow, PremiumItem};

    fn shop() -> PremiumShopView {
        let offer = |group: &str, price, category| PremiumItem {
            code: format!("{group}-{price}"),
            group: Some(group.into()),
            category,
            price,
            duration_hours: Some(24),
            effects: [("metal".into(), 10.0)].into(),
            active: true,
        };
        PremiumShopView {
            travel: None,
            paid_boosts: "all".into(),
            requires_two_factor: false,
            needs_two_factor: false,
            balance: 5000,
            sales: vec![],
            effects: vec![],
            resource_packs: vec![],
            items: vec![
                offer("production", 1, PremiumCategory::ResourcePack),
                offer("production", 1200, PremiumCategory::Booster),
                offer("production", 500, PremiumCategory::Booster),
                offer("research", 900, PremiumCategory::Booster),
                offer("geologist", 5000, PremiumCategory::Officer),
            ],
        }
    }

    #[test]
    fn restricts_the_spend_to_earned_allowance_balance_and_authentication() {
        let mut view = shop();
        let pick = |v: &PremiumShopView, budget| choose(v, budget, Personality::Miner, 1);
        assert!(pick(&view, 499).is_none());
        let plan = pick(&view, 500).unwrap().plan();
        assert_eq!(plan.kind, "shop");
        assert_eq!(
            plan.action,
            json!({"itemCode":"production-500","price":500,"universeId":1})
        );
        view.requires_two_factor = true;
        assert!(pick(&view, 5000).is_none());
        view.requires_two_factor = false;
        view.balance = 499;
        assert!(pick(&view, 5000).is_none());
    }

    #[test]
    fn skips_active_effect_groups_and_obeys_the_universe_policy() {
        let mut view = shop();
        assert_eq!(
            choose(&view, 5000, Personality::Explorer, 1).unwrap().code,
            "research-900"
        );
        view.effects.push(PremiumEffectRow {
            item_code: "production-1200".into(),
            group: "production".into(),
            effects: Default::default(),
            starts_at_unix: 1,
            ends_at_unix: 2,
        });
        for (policy, expected) in [
            ("none", None),
            ("unknown", None),
            ("officers", Some(5000)),
            ("boosters", Some(900)),
            ("no_packs", Some(5000)),
        ] {
            view.paid_boosts = policy.into();
            assert_eq!(
                choose(&view, 5000, Personality::Miner, 1).map(|c| c.price),
                expected
            );
        }
    }
}
