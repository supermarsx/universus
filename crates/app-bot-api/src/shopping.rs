//! An optional, self-only purchase. The shop supplies the same offers, prices,
//! active effects and authentication policy a player sees.
use adapter_provider_bot::Personality;
use platform_db::{
    BotPlan, BotTurn, CosmeticOffer, CosmeticPurchaseInput, Database, PremiumCategory,
    PremiumPurchaseInput, PremiumShopView,
};
use serde_json::json;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    code: String,
    price: i32,
    universe_id: i64,
    cosmetic_kind: Option<&'static str>,
}

impl Choice {
    pub(crate) fn plan(&self) -> BotPlan {
        let mut action =
            json!({"itemCode":self.code, "price":self.price,"universeId":self.universe_id});
        if let Some(kind) = self.cosmetic_kind {
            action["cosmeticKind"] = kind.into();
        }
        BotPlan {
            kind: "shop",
            key: format!("shop:{}", self.code),
            action,
            why: "reinvest_finds",
        }
    }

    pub(crate) async fn act(&self, database: &Database, turn: &BotTurn) -> Result<(), String> {
        if self.universe_id != turn.universe_id
            || turn.removing
            || !turn.capabilities.shop
            || i64::from(self.price) > turn.capabilities.daily_shop_budget
        {
            return Err("Shop spending disabled or over budget".into());
        }
        if let Some(kind) = self.cosmetic_kind {
            match kind {
                "avatar" if turn.capabilities.avatar => (),
                "badge" if turn.capabilities.badges => (),
                _ => return Err("Profile purchases disabled".into()),
            }
            return database
                .buy_cosmetic(
                    turn.user_id,
                    &CosmeticPurchaseInput {
                        command_id: format!("{}-shop", turn.command_id()),
                        code: self.code.clone(),
                        price: self.price,
                        promo_code: None,
                    },
                )
                .await
                .map(|_| ())
                .map_err(|error| error.to_string());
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
    if shop.requires_two_factor || shop.needs_two_factor {
        return Ok(None);
    }
    if turn.capabilities.avatar || turn.capabilities.badges {
        let offers = database
            .cosmetic_shop(turn.user_id)
            .await
            .map_err(|e| e.to_string())?;
        let budget = allowance.min(i64::from(shop.balance));
        // Complete a profile first. A bot need not buy a whole wardrobe.
        if turn.capabilities.avatar
            && !offers
                .iter()
                .any(|o| o.owned && o.cosmetic.kind == "avatar")
        {
            if let Some(choice) = appearance(&offers, turn, budget, "avatar", |_| true) {
                return Ok(Some(choice));
            }
        }
        if turn.capabilities.badges
            && offers
                .iter()
                .any(|o| o.cosmetic.kind == "badge" && !o.owned && o.unlocked)
        {
            let badges = database.badges_of(Some(turn.user_id)).await?;
            if let Some(choice) = appearance(&offers, turn, budget, "badge", |code| {
                badges
                    .iter()
                    .any(|b| b.public && b.code == code && b.earned_at_unix.is_none())
            }) {
                return Ok(Some(choice));
            }
        }
    }
    Ok(choose(
        &shop,
        allowance,
        turn.profile.personality,
        turn.universe_id,
    ))
}

// Skip limited editions, promotions, and all kinds that cannot appear on
// this profile. Seeded selection varies the portrait across computer players.
fn appearance(
    offers: &[CosmeticOffer],
    turn: &BotTurn,
    budget: i64,
    kind: &'static str,
    usable: impl Fn(&str) -> bool,
) -> Option<Choice> {
    let choices: Vec<_> = offers
        .iter()
        .filter_map(|offer| {
            let item = &offer.cosmetic;
            let price = item.price?;
            if offer.owned
                || !offer.unlocked
                || !item.active
                || offer.sale.is_some()
                || item.kind != kind
                || item.rarity != "common"
                || item.stock_limit.is_some()
                || price <= 0
                || i64::from(price) > budget
                || !usable(&item.code)
            {
                return None;
            }
            Some((price, &item.code))
        })
        .collect();
    let cheapest = choices.iter().map(|(price, _)| *price).min()?;
    let mut matching = choices.iter().filter(|(price, _)| *price == cheapest);
    let index = turn
        .profile
        .seed
        .rem_euclid(matching.clone().count() as i64) as usize;
    let (_, code) = matching.nth(index)?;
    Some(Choice {
        code: code.to_string(),
        price: cheapest,
        universe_id: turn.universe_id,
        cosmetic_kind: Some(kind),
    })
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
            ["geologist", "production", "building", "research"]
        }
        Personality::Explorer => ["technocrat", "research", "production", "building"],
        Personality::Aggressive => ["admiral", "fleet_speed", "production", "research"],
        Personality::Defensive => ["engineer", "building", "production", "research"],
        Personality::Balanced => ["commander", "production", "building", "research"],
    };
    shop.items
        .iter()
        .filter_map(|item| {
            if shop
                .sales
                .iter()
                .any(|sale| sale.code == item.code && sale.stock_left.is_some())
            {
                return None;
            }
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
            cosmetic_kind: None,
        })
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn cosmetics_only_world_rechecks_stock_and_permissions_then_displays_purchase() {
        for (kind, capability, code, display) in [
            ("avatar", "avatar", "comet-avatar", "avatar_equip"),
            ("badge", "badges", "cargo-cult-badge", "badge_display"),
        ] {
            let yard = crate::bot_support::Yard::create().await;
            let bot = yard.bots(1, Some("miner"), 5).await[0];
            let db = &yard.database;
            yard.run(&format!(r#"
                UPDATE config_parameters SET current_value='true' WHERE parameter_key='bots.enabled';
                UPDATE config_parameters SET current_value='false' WHERE parameter_key='auth.require_2fa_for_purchases';
                UPDATE universes SET game_settings=game_settings || '{{"gameplay.paid_boosts":"none"}}'::jsonb WHERE id=1;
                UPDATE bots SET capabilities=jsonb_build_object('shop',true,'daily_shop_budget',500,'badges',false,'avatar',false,'{capability}',true);
                UPDATE cosmetics SET active=(code='{code}');
                UPDATE cosmetics SET matrix_level=NULL WHERE code='{code}';
                INSERT INTO dark_matter_ledger(user_id,kind,amount,reference) VALUES({bot},'expedition',1200,'trip-1');
                UPDATE config_parameters SET current_value='1' WHERE parameter_key='flex_shop.common';
            "#)).await;
            let turn = db.claim_bot_turn().await.unwrap().unwrap();
            assert!(consider(db, &turn).await.unwrap().is_none());
            yard.run("UPDATE config_parameters SET current_value='0' WHERE parameter_key='flex_shop.common'").await;
            let choice = consider(db, &turn).await.unwrap().unwrap();
            assert_eq!(choice.code, code);
            assert_eq!(choice.plan().action["cosmeticKind"], kind);
            assert!(choice.act(db, &turn).await.is_err());
            assert!(db.plan_bot_turn(&turn, &choice.plan()).await.unwrap());
            yard.run("UPDATE config_parameters SET current_value='true' WHERE parameter_key='auth.require_2fa_for_purchases'").await;
            assert!(choice.act(db, &turn).await.is_err());
            yard.run("UPDATE config_parameters SET current_value='false' WHERE parameter_key='auth.require_2fa_for_purchases';
                UPDATE config_parameters SET current_value='1' WHERE parameter_key='flex_shop.common'").await;
            assert!(choice.act(db, &turn).await.is_err());
            yard.run("UPDATE config_parameters SET current_value='0' WHERE parameter_key='flex_shop.common'").await;
            choice.act(db, &turn).await.unwrap();
            choice.act(db, &turn).await.unwrap();
            db.close_bot_turn(&turn, None).await.unwrap();
            turn.finish(None).await.unwrap();
            assert_eq!(
                yard.number("SELECT COUNT(*) FROM premium_purchases").await,
                1
            );
            assert_eq!(yard.number("SELECT COUNT(*) FROM payment_orders").await, 0);
            assert_eq!(
                yard.number_of(format!("SELECT COALESCE(bot_shop_allowance({bot}),0)"))
                    .await,
                0
            );
            assert_eq!(yard.number_of(format!("SELECT SUM(amount)::BIGINT FROM dark_matter_ledger WHERE user_id={bot} AND kind='shop'")).await,-i64::from(choice.price));
            yard.run("UPDATE bots SET next_turn_at=now()-INTERVAL '1 second'")
                .await;
            let next = db.claim_bot_turn().await.unwrap().unwrap();
            let show = crate::profile::plan(db, &next).await.unwrap().unwrap();
            assert_eq!(show.plan().kind, display);
            assert!(db.plan_bot_turn(&next, &show.plan()).await.unwrap());
            show.perform(db, &next).await.unwrap();
            db.close_bot_turn(&next, None).await.unwrap();
            next.finish(None).await.unwrap();
            if kind == "avatar" {
                assert!(db
                    .owned_cosmetics(bot)
                    .await
                    .unwrap()
                    .iter()
                    .any(|c| c.cosmetic.code == code && c.worn));
            } else {
                assert!(db
                    .badges_of(Some(bot))
                    .await
                    .unwrap()
                    .iter()
                    .any(|b| b.code == code && b.display_slot == Some(1)));
            }
        }
    }

    #[test]
    fn prefers_a_fitting_timed_officer_when_affordable_and_never_extends_it() {
        let mut view = shop();
        let pick = |v: &PremiumShopView| choose(v, 5000, Personality::Miner, 1).unwrap().code;
        assert_eq!(pick(&view), "geologist-5000");
        view.effects.push(PremiumEffectRow {
            item_code: "geologist-5000".into(),
            group: "geologist".into(),
            effects: Default::default(),
            starts_at_unix: 1,
            ends_at_unix: 2,
        });
        assert_eq!(pick(&view), "production-500");
    }

    #[tokio::test]
    async fn only_planned_self_purchases_spend_expedition_finds() {
        let yard = crate::bot_support::Yard::create().await;
        let bot = yard.bots(1, Some("miner"), 5).await[0];
        yard.run("UPDATE config_parameters SET current_value='true' WHERE parameter_key='bots.enabled';
                  UPDATE config_parameters SET current_value='false' WHERE parameter_key='auth.require_2fa_for_purchases';
                  UPDATE bots SET capabilities='{\"shop\":true,\"daily_shop_budget\":500,\"avatar\":false,\"badges\":false}'").await;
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
            flex_shop: Default::default(),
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
