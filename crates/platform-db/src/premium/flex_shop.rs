//! Personal, non-giftable orders priced from the active catalogue. A quote
//! is a preview, never a reservation, discount or permission to spend.
use super::*;
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Default, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FlexShop {
    officers: bool,
    boosters: bool,
    packs: bool,
    min_days: i32,
    max_days: i32,
    short_premium: i32,
    pack_min: i32,
    pack_max: i32,
    pack_premium: i32,
}

pub(super) async fn policy<C: GenericClient + Sync>(
    db: &C,
    world: i64,
) -> Result<FlexShop, PremiumShopError> {
    let rows = db
        .query(
            "SELECT parameter_key, COALESCE(u.game_settings->>parameter_key,current_value)
         FROM universes u CROSS JOIN config_parameters
         WHERE u.id=$1 AND parameter_key LIKE 'flex_shop.%' AND retired_at IS NULL",
            &[&world],
        )
        .await?;
    let fields = rows
        .iter()
        .map(|r| (r.get::<_, &str>(0), r.get::<_, &str>(1)))
        .collect::<BTreeMap<_, _>>();
    let number = |key| {
        fields
            .get(key)
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(-1)
    };
    let enabled = |key| fields.get(key) == Some(&"true");
    let mut rules = FlexShop {
        officers: enabled("flex_shop.officers"),
        boosters: enabled("flex_shop.boosters"),
        packs: enabled("flex_shop.packs"),
        min_days: number("flex_shop.min_days"),
        max_days: number("flex_shop.max_days"),
        short_premium: number("flex_shop.short_premium"),
        pack_min: number("flex_shop.pack_min"),
        pack_max: number("flex_shop.pack_max"),
        pack_premium: number("flex_shop.pack_premium"),
    };
    if rules.min_days < 1
        || rules.max_days < rules.min_days
        || rules.max_days > 365
        || rules.short_premium < 0
    {
        rules.officers = false;
        rules.boosters = false;
    }
    if rules.pack_min < 1 || rules.pack_max < rules.pack_min || rules.pack_premium < 0 {
        rules.packs = false;
    }
    Ok(rules)
}

pub struct CustomOrder<'a> {
    pub item: &'a str,
    pub days: Option<i32>,
    pub planet_id: Option<i32>,
}

pub struct CustomConfirmation<'a> {
    pub command_id: &'a str,
    pub quote_id: &'a str,
    pub price: i32,
}

// The surcharge is a rational number of percent. Apply it before rounding,
// even for a fractional percentage. A single allowed value is the long rate.
fn surcharge(value: i32, min: i32, max: i32, rate: i32, pack: bool) -> (i128, i128) {
    let square = i128::from((max - min).max(1)).pow(2);
    let extra = i128::from(max - value).pow(2);
    let numerator = i128::from(rate) * (extra + if pack { square } else { 0 });
    (numerator, square)
}

fn customize(
    item: &mut PremiumItem,
    order: &CustomOrder<'_>,
    rules: &FlexShop,
    balance: i32,
) -> Result<(Value, f64), PremiumShopError> {
    let invalid = PremiumShopError::Invalid("purchase");
    let disabled = PremiumShopError::Conflict("paid_boosts_disabled");
    let mut resources = Value::Null;
    let base = i128::from(item.price);
    if base <= 0 {
        return Err(invalid);
    }
    let (premium, scale) = match item.category {
        PremiumCategory::Booster | PremiumCategory::Officer => {
            if !(if item.category == PremiumCategory::Booster {
                rules.boosters
            } else {
                rules.officers
            }) {
                return Err(disabled);
            }
            let Some(days) = order.days else {
                return Err(invalid);
            };
            if order.planet_id.is_some() || !(rules.min_days..=rules.max_days).contains(&days) {
                return Err(invalid);
            }
            let Some(hours) = item.duration_hours.filter(|h| *h > 0) else {
                return Err(invalid);
            };
            let (premium, scale) = surcharge(
                days,
                rules.min_days,
                rules.max_days,
                rules.short_premium,
                false,
            );
            let numerator = base * i128::from(days) * 24 * (100 * scale + premium);
            let divisor = i128::from(hours) * 100 * scale;
            item.price = i32::try_from((numerator + divisor - 1) / divisor)
                .map_err(|_| PremiumShopError::Invalid("price"))?;
            item.duration_hours = Some(days * 24);
            (premium, scale)
        }
        PremiumCategory::ResourcePack => {
            if !rules.packs {
                return Err(disabled);
            }
            if order.planet_id.is_none()
                || order.days.is_some()
                || item.code != "pack-starter"
                || !(rules.pack_min..=rules.pack_max).contains(&balance)
            {
                return Err(invalid);
            }
            let (premium, scale) = surcharge(
                balance,
                rules.pack_min,
                rules.pack_max,
                rules.pack_premium,
                true,
            );
            resources = json!({});
            for key in ["metal", "crystal", "deuterium"] {
                let Some(&units) = item.effects.get(key) else {
                    return Err(invalid);
                };
                if units.fract() != 0.0 || !(1.0..=i32::MAX as f64).contains(&units) {
                    return Err(invalid);
                }
                let amount = (i128::from(units as i32) * i128::from(balance) * 100)
                    .checked_mul(scale)
                    .ok_or(PremiumShopError::Invalid("purchase"))?
                    / (base * (100 * scale + premium));
                let amount =
                    i64::try_from(amount).map_err(|_| PremiumShopError::Invalid("purchase"))?;
                if !(1..=9_007_199_254_740_991).contains(&amount) {
                    return Err(invalid);
                }
                resources[key] = json!(amount);
                item.effects.insert(key.into(), amount as f64);
            }
            item.price = balance;
            (premium, scale)
        }
    };
    Ok((
        resources,
        ((premium * 100 + scale / 2) / scale) as f64 / 100.0,
    ))
}

impl Database {
    /// None previews a quote. Some requires the same complete server calculation
    /// under the locks protecting this purchase, including the player's balance.
    pub async fn custom_premium_order(
        &self,
        user: i32,
        order: &CustomOrder<'_>,
        confirmation: Option<&CustomConfirmation<'_>>,
    ) -> Result<Value, PremiumShopError> {
        if order.item.len() > 60
            || order.item.is_empty()
            || confirmation.is_some_and(|c| {
                !(8..=64).contains(&c.command_id.len())
                    || !c.command_id.is_ascii()
                    || c.quote_id.len() != 64
                    || c.price <= 0
            })
        {
            return Err(PremiumShopError::Invalid("purchase"));
        }
        let mut client = self.premium_client().await?;
        let tx = client.transaction().await?;
        let closed = closed_to_deliveries(&tx, user).await?;
        if let Some(planet) = order.planet_id {
            lock_planet(&tx, user, planet, None).await?;
        }
        let player = tx
            .query_opt(
                "SELECT dark_matter,universe_id FROM users WHERE id=$1 FOR NO KEY UPDATE",
                &[&user],
            )
            .await?
            .ok_or(PremiumShopError::NotFound("player"))?;
        let balance: i32 = player.get(0);
        let world: i64 = player.get(1);
        if let Some(c) = confirmation {
            if let Some(row) = tx
                .query_opt(
                    "SELECT answer FROM premium_purchases WHERE user_id=$1 AND command_id=$2",
                    &[&user, &c.command_id],
                )
                .await?
            {
                let prior: Value = row.get(0);
                return if prior["quoteId"] == c.quote_id
                    && prior["price"] == c.price
                    && prior["item"] == order.item
                    && prior["days"] == json!(order.days)
                    && prior["planetId"] == json!(order.planet_id)
                {
                    Ok(prior)
                } else {
                    Err(PremiumShopError::Conflict("command_id_reused"))
                };
            }
        }
        if let Some(error) = closed {
            return Err(error);
        }
        if !email_is_verified(&*tx, user).await? {
            return Err(PremiumShopError::EmailUnverified);
        }
        require_purchase_factor(&tx, user).await?;
        tx.query("SELECT id FROM universes WHERE id=$1 FOR SHARE", &[&world])
            .await?;
        tx.query("SELECT parameter_id FROM config_parameters WHERE parameter_key LIKE 'flex_shop.%' OR parameter_key='gameplay.paid_boosts' ORDER BY parameter_id FOR SHARE",&[]).await?;
        let rules = policy(&*tx, world).await?;
        let mut item = locked_shop_item(&tx, order.item).await?;
        ensure_allowed(&tx, &[user], item.category).await?;
        crate::promotions::refuse_own_price(&tx, user, "item", order.item).await?;
        if item.category == PremiumCategory::ResourcePack
            && confirmation.is_some_and(|c| c.price != balance)
        {
            return Err(PremiumShopError::Conflict("price_changed"));
        }
        let catalogue = item.as_json();
        let (resources, percent) = customize(&mut item, order, &rules, balance)?;
        if order.planet_id.is_some() {
            check_pack_limit(&tx, user, None, &item).await?;
        }
        let mut answer = json!({"item":order.item,"price":item.price,"balance":balance,"days":order.days,"planetId":order.planet_id,"resources":resources,"premiumPercent":percent});
        let context = json!([user, world, rules, catalogue, &answer]);
        let fingerprint = format!("{:x}", Sha256::digest(context.to_string().as_bytes()));
        answer["quoteId"] = json!(fingerprint);
        let Some(c) = confirmation else {
            tx.rollback().await?;
            return Ok(answer);
        };
        if c.price != item.price || c.quote_id != fingerprint {
            return Err(PremiumShopError::Conflict("price_changed"));
        }
        let purchase:i64=tx.query_one("INSERT INTO premium_purchases(user_id,command_id,item_code,planet_id,item,price,regular_price)
          VALUES($1,$2,$3,$4,$5,$6,$6) RETURNING id",&[&user,&c.command_id,&item.code,&order.planet_id,&item.as_json(),&item.price]).await?.get(0);
        answer["balance"] = pay(&tx, user, item.price, "shop", &purchase.to_string())
            .await?
            .into();
        add_purchase_points(&tx, user, purchase, item.price).await?;
        if let Some(planet) = order.planet_id {
            add_resources(&tx, Site::Planet(planet), item.resources()).await?;
        } else {
            answer["endsAt"] = start_effect(&tx, user, Some(purchase), &item).await?.into();
        }
        answer["purchaseId"] = purchase.into();
        answer["paid"] = item.price.into();
        tx.execute(
            "UPDATE premium_purchases SET answer=$2 WHERE id=$1",
            &[&purchase, &answer],
        )
        .await?;
        tx.commit().await?;
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_flex_shop_rates_round_once_in_the_players_currency() {
        let rules = FlexShop {
            officers: true,
            boosters: true,
            packs: true,
            min_days: 1,
            max_days: 5,
            short_premium: 50,
            pack_min: 100,
            pack_max: 300,
            pack_premium: 20,
        };
        let officer = PremiumItem {
            code: "officer-commander".into(),
            category: PremiumCategory::Officer,
            price: 5000,
            duration_hours: Some(168),
            effects: BTreeMap::new(),
            group: Some("commander".into()),
            active: true,
        };
        for (days, expected, premium) in [(1, 1072, 50.0), (3, 2411, 12.5), (5, 3572, 0.0)] {
            let mut item = officer.clone();
            let order = CustomOrder {
                item: &officer.code,
                days: Some(days),
                planet_id: None,
            };
            assert_eq!(customize(&mut item, &order, &rules, 0).unwrap().1, premium);
            assert_eq!(item.price, expected);
            assert_eq!(item.duration_hours, Some(days * 24));
        }
        let pack = PremiumItem {
            code: "pack-starter".into(),
            category: PremiumCategory::ResourcePack,
            price: 1000,
            duration_hours: None,
            effects: BTreeMap::from([
                ("metal".into(), 50000.0),
                ("crystal".into(), 30000.0),
                ("deuterium".into(), 10000.0),
            ]),
            group: None,
            active: true,
        };
        let order = CustomOrder {
            item: &pack.code,
            days: None,
            planet_id: Some(1),
        };
        for (balance, expected, premium) in
            [(100, 3571, 40.0), (200, 8000, 25.0), (300, 12500, 20.0)]
        {
            let mut item = pack.clone();
            assert_eq!(
                customize(&mut item, &order, &rules, balance).unwrap().1,
                premium
            );
            assert_eq!(item.resources()[0], expected);
            assert_eq!(item.price, balance);
        }
        assert!(customize(&mut pack.clone(), &order, &rules, 301).is_err());
    }
}
