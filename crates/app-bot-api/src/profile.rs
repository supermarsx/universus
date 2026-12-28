//! Personal touches use only this player's earned badges and owned portraits.
//! No shop purchases and no authority to hand out gameplay rewards.
use platform_db::{BadgeChoice, BotPlan, BotTurn, Database};
use serde_json::json;

#[derive(Debug)]
enum Action {
    Claim(i32),
    Display(Vec<i32>),
    Equip(String),
}

#[derive(Debug)]
pub(crate) struct Choice {
    user: i32,
    world: i64,
    turn: i64,
    action: Action,
}

impl Choice {
    pub(crate) fn plan(&self) -> BotPlan {
        let (kind, key, mut action, why) = match &self.action {
            Action::Claim(id) => (
                "badge_claim",
                format!("badge_claim:{id}"),
                json!({"badgeId":id}),
                "Collect a public badge earned through play",
            ),
            Action::Display(ids) => (
                "badge_display",
                "badge_display".to_string(),
                json!({"badgeIds":ids}),
                "Show recent badges on my profile",
            ),
            Action::Equip(code) => (
                "avatar_equip",
                format!("avatar_equip:{code}"),
                json!({"code":code}),
                "Wear a portrait from my collection",
            ),
        };
        action["universeId"] = json!(self.world);
        BotPlan {
            kind,
            key,
            action,
            why,
        }
    }

    pub(crate) async fn perform(&self, database: &Database, turn: &BotTurn) -> Result<(), String> {
        if (self.user, self.world, self.turn) != (turn.user_id, turn.universe_id, turn.turn)
            || turn.removing
            || !database.approve_bot_profile(turn, &self.plan()).await?
        {
            return Err("Profile order no longer available".into());
        }
        match &self.action {
            Action::Claim(_) => Ok(()),
            Action::Display(ids) => match database.show_badges(self.user, ids).await? {
                BadgeChoice::Saved => Ok(()),
                _ => Err("Badge selection no longer available".into()),
            },
            Action::Equip(code) => database
                .wear_cosmetic(self.user, code)
                .await
                .map_err(|_| "Portrait no longer available".to_string()),
        }
    }
}

pub(crate) async fn plan(database: &Database, turn: &BotTurn) -> Result<Option<Choice>, String> {
    if turn.removing {
        return Ok(None);
    }
    let user = turn.user_id;
    let choose = |action| {
        Some(Choice {
            user,
            world: turn.universe_id,
            turn: turn.turn,
            action,
        })
    };
    if turn.capabilities.badges {
        if let Some(id) = database.next_bot_badge(turn).await? {
            return Ok(choose(Action::Claim(id)));
        }
        let mut earned = database.badges_of(Some(user)).await?;
        earned.retain(|b| b.public && b.earned_at_unix.is_some());
        earned.sort_by_key(|b| std::cmp::Reverse((b.earned_at_unix, b.id)));
        let recent: Vec<_> = earned.iter().take(3).collect();
        if recent.iter().enumerate().any(|(i, b)| {
            b.visibility.as_deref() != Some("selected") || b.display_slot != Some((i + 1) as i16)
        }) {
            return Ok(choose(Action::Display(
                recent.iter().map(|b| b.id).collect(),
            )));
        }
    }
    if turn.capabilities.avatar {
        let mut owned = database
            .owned_cosmetics(user)
            .await
            .map_err(|_| "Portraits unavailable".to_string())?;
        owned.retain(|item| item.cosmetic.kind == "avatar");
        if !owned.is_empty() {
            // Keep a portrait for at least 144 turns unless ownership changes.
            let index = (turn.profile.seed.wrapping_add(turn.turn / 144))
                .rem_euclid(owned.len() as i64) as usize;
            let item = &owned[index];
            if !item.worn
                && database
                    .bot_can_wear_portrait(user, &item.cosmetic.code)
                    .await?
            {
                return Ok(choose(Action::Equip(item.cosmetic.code.clone())));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "../../platform-db/tests/bot_support/mod.rs"]
mod bot_support;

#[cfg(test)]
mod tests {
    use super::*;
    use bot_support::Yard;
    use platform_db::StaffChange;

    async fn turn(yard: &Yard, kind: Option<&str>) {
        yard.run("UPDATE bots SET next_turn_at=now()-INTERVAL '1 second'")
            .await;
        let db = &yard.database;
        let turn = db.claim_bot_turn().await.unwrap().unwrap();
        let choice = plan(db, &turn).await.unwrap();
        assert_eq!(choice.as_ref().map(|c| c.plan().kind), kind);
        if let Some(choice) = choice {
            assert!(choice.perform(db, &turn).await.is_err());
            assert!(db.plan_bot_turn(&turn, &choice.plan()).await.unwrap());
            choice.perform(db, &turn).await.unwrap();
            db.close_bot_turn(&turn, None).await.unwrap();
        }
        turn.finish(None).await.unwrap();
    }

    #[tokio::test]
    async fn earned_badges_without_rewards_or_unplanned_claims() {
        let yard = Yard::create().await;
        let user = yard.bots(1, None, 6).await[0];
        yard.run(&format!(
            "INSERT INTO player_statistics(user_id,stat,value)
                           VALUES ({user},'highest_research_level',10);
                           UPDATE achievements SET is_active=(code='scholar')"
        ))
        .await;
        turn(&yard, None).await;
        yard.run("UPDATE bots SET capabilities=jsonb_build_object('badges',true)")
            .await;
        turn(&yard, Some("badge_claim")).await;
        yard.database.process_achievements().await.unwrap();
        turn(&yard, Some("badge_display")).await;
        turn(&yard, None).await;
        assert_eq!(
            yard.number(&format!(
                "SELECT count(*) FROM user_badges WHERE user_id={user} AND display_slot=1"
            ))
            .await,
            1
        );
        assert_eq!(
            yard.number(&format!(
                "SELECT count(*) FROM user_achievements WHERE user_id={user}"
            ))
            .await,
            0
        );
        assert_eq!(yard.number(&format!("SELECT count(*) FROM dark_matter_ledger WHERE user_id={user} AND kind='achievement'")).await,0);
    }

    #[tokio::test]
    async fn portrait_requires_ownership_and_respects_purchase_policy() {
        let yard = Yard::create().await;
        let user = yard.bots(1, None, 6).await[0];
        let request = || StaffChange::ShopGrant {
            user_id: user,
            code: "doomer-avatar".into(),
            cosmetic: true,
            planet_id: None,
            expected_price: 300,
        };
        assert!(yard.change(request()).await.is_err());
        yard.run(
            "UPDATE bots SET capabilities=jsonb_build_object('avatar',true);
                  UPDATE cosmetics SET stock_limit=3 WHERE code='doomer-avatar'",
        )
        .await;
        assert!(yard.change(request()).await.is_err());
        turn(&yard, None).await;
        yard.run("UPDATE cosmetics SET stock_limit=NULL WHERE code='doomer-avatar'")
            .await;
        let asked = yard.change(request()).await.unwrap();
        assert_eq!(asked["waiting"], true);
        yard.change(StaffChange::DecideGrant {
            grant_id: asked["grantId"].as_i64().unwrap(),
            approve: true,
            single_shard: true,
        })
        .await
        .unwrap();
        yard.run("UPDATE config_parameters SET current_value='true' WHERE parameter_key='auth.require_2fa_for_purchases'").await;
        turn(&yard, None).await;
        yard.run("UPDATE config_parameters SET current_value='false' WHERE parameter_key='auth.require_2fa_for_purchases'").await;
        turn(&yard, Some("avatar_equip")).await;
        turn(&yard, None).await;
        assert!(yard
            .database
            .owned_cosmetics(user)
            .await
            .unwrap()
            .iter()
            .any(|c| c.worn && c.cosmetic.code == "doomer-avatar"));
        assert_eq!(
            yard.number(&format!(
                "SELECT count(*) FROM premium_purchases WHERE user_id={user}"
            ))
            .await,
            0
        );
    }
}
