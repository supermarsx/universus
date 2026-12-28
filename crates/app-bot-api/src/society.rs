//! Optional alliance turns. Only the player's own messages, public directory,
//! alliance settings and the player's own stocks and action history are used.
use platform_db::{AllianceError, AllianceFoundInput, BotPlan, BotTurn, Database, BOT_MARK};
use serde_json::json;

#[derive(Debug)]
enum Order {
    Found(AllianceFoundInput),
    Apply(i32),
    Join(i32, i32),
    Accept(i32, i32),
}

#[derive(Debug)]
pub(crate) struct Choice {
    user: i32,
    world: i64,
    turn: i64,
    order: Order,
}

impl Choice {
    pub(crate) fn plan(&self) -> BotPlan {
        let (kind, key, mut action, why) = match &self.order {
            Order::Found(found) => (
                "alliance_create",
                "alliance_create".into(),
                json!({"planetId":found.planet_id,"name":found.name,"tag":found.tag}),
                "Found an alliance with spare crystal",
            ),
            Order::Apply(alliance) => (
                "alliance_apply",
                format!("alliance_apply:{alliance}"),
                json!({"allianceId":alliance}),
                "Apply to a recruiting computer-led alliance",
            ),
            Order::Join(alliance, invitation) => (
                "alliance_join",
                format!("alliance_join:{invitation}"),
                json!({"allianceId":alliance,"invitationId":invitation}),
                "Accept a received invitation",
            ),
            Order::Accept(alliance, application) => (
                "alliance_accept",
                format!("alliance_accept:{application}"),
                json!({"allianceId":alliance,"applicationId":application}),
                "Admit a waiting recruit while there is space",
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

    pub(crate) async fn act(&self, database: &Database, turn: &BotTurn) -> Result<(), String> {
        if (self.user, self.world, self.turn) != (turn.user_id, turn.universe_id, turn.turn) {
            return Err("Alliance decision belongs to another turn".into());
        }
        let result = match &self.order {
            Order::Found(found) => database.found_alliance(self.user, found).await.map(|_| ()),
            Order::Apply(id) => database
                .apply_to_alliance(self.user, *id, "")
                .await
                .map(|_| ()),
            Order::Join(_, id) => {
                database
                    .answer_alliance_invitation(self.user, *id, true)
                    .await
            }
            Order::Accept(_, id) => {
                database
                    .answer_alliance_application(self.user, *id, true)
                    .await
            }
        };
        result.map_err(|error| match error {
            AllianceError::Database(_) | AllianceError::Retryable(_) => {
                "Alliance order unavailable".into()
            }
            other => other.to_string(),
        })
    }
}

/// A six-digit base-36 callsign fits even the largest positive INTEGER user id.
fn identity(user: i32, seed: i64) -> (String, String) {
    let callsign: String = (0..6)
        .rev()
        .map(|n| {
            let index = (user.unsigned_abs() / 36u32.pow(n)) % 36;
            b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"[index as usize] as char
        })
        .collect();
    let names = [
        "Dawn Meridian",
        "Vesper Guard",
        "Helix Convoy",
        "Zenith Watch",
        "Aurora Pact",
        "Solstice Fleet",
        "Orion Compact",
        "Lunar Accord",
    ];
    let name = names[seed.rem_euclid(names.len() as i64) as usize];
    let tag = format!("C{callsign}");
    (format!("{name} {tag}"), tag)
}

pub(crate) async fn consider(
    database: &Database,
    turn: &BotTurn,
) -> Result<Option<Choice>, String> {
    let caps = &turn.capabilities;
    if turn.removing || !(caps.alliance_create || caps.alliance_join) {
        return Ok(None);
    }
    let Some(rules) = database.bot_society_rules(turn).await? else {
        return Ok(None);
    };
    let user = turn.user_id;
    let world = turn.universe_id;
    let choose = |order| {
        Some(Choice {
            user,
            world,
            turn: turn.turn,
            order,
        })
    };
    let tried = |key: &str| rules.recent.iter().any(|past| past == key);

    match database.alliance_home(user).await {
        Ok(home) => {
            let group = home.profile;
            if !caps.alliance_create
                || group.founder_id != user
                || group.universe_id != world
                || !group.applications_open
                || group.member_count >= rules.capacity
            {
                return Ok(None);
            }
            // Applications are already ordered oldest first. A failed
            // applicant must not block other applicants indefinitely.
            let waiting = database.alliance_applications(user).await.map_err(text)?;
            return Ok(waiting
                .into_iter()
                .find(|row| {
                    row.alliance_id == group.id
                        && row.user_id != user
                        && row.score >= 0
                        && !tried(&format!("alliance_accept:{}", row.id))
                })
                .and_then(|row| choose(Order::Accept(group.id, row.id))));
        }
        Err(AllianceError::NotMember) => {}
        Err(error) => return Err(text(error)),
    }

    if caps.alliance_join {
        // Only a direct invitation allows joining a human-led alliance.
        let invitations = database
            .received_alliance_invitations(user)
            .await
            .map_err(text)?;
        for invite in invitations.iter().take(5) {
            if tried(&format!("alliance_join:{}", invite.id)) {
                continue;
            }
            match database.alliance_profile(user, invite.alliance_id).await {
                Ok(group) if group.universe_id == world && group.member_count < rules.capacity => {
                    return Ok(choose(Order::Join(group.id, invite.id)));
                }
                Ok(_) | Err(AllianceError::NotFound(_)) => {}
                Err(error) => return Err(text(error)),
            }
        }
    }
    if !database
        .own_alliance_applications(user)
        .await
        .map_err(text)?
        .is_empty()
    {
        return Ok(None);
    }
    if caps.alliance_join
        && !rules
            .recent
            .iter()
            .any(|key| key.starts_with("alliance_apply:"))
    {
        let (visible, _) = database
            .alliance_directory(user, "", 1)
            .await
            .map_err(text)?;
        if let Some(group) = visible
            .iter()
            .filter(|group| {
                group.universe_id == world
                    && group.applications_open
                    && group.founder_name.ends_with(BOT_MARK)
                    && group.member_count < rules.capacity
            })
            .min_by_key(|group| (group.member_count, group.id))
        {
            return Ok(choose(Order::Apply(group.id)));
        }
    }
    if !caps.alliance_create || tried("alliance_create") || rules.capacity < 2 {
        return Ok(None);
    }
    let planets = database
        .gameplay_planets_for_user(&user.to_string())
        .await?;
    let Some(planet) = planets
        .iter()
        .filter(|p| p.universe_id == world && p.crystal >= rules.cost.saturating_mul(2))
        .max_by_key(|p| p.crystal)
    else {
        return Ok(None);
    };
    let (name, tag) = identity(user, turn.profile.seed);
    Ok(choose(Order::Found(AllianceFoundInput {
        name,
        tag,
        description: String::new(),
        planet_id: planet
            .id
            .parse::<i32>()
            .map_err(|error| error.to_string())?,
    })))
}

fn text(error: AllianceError) -> String {
    error.to_string()
}

#[cfg(test)]
#[path = "../../platform-db/tests/bot_support/mod.rs"]
mod bot_support;

#[cfg(test)]
mod tests {
    use super::*;
    use bot_support::Yard;

    async fn claim(yard: &Yard, user: i32) -> BotTurn {
        yard.run(&format!(
            "UPDATE bots SET next_turn_at = CASE WHEN user_id = {user}
             THEN now() - INTERVAL '1 second' ELSE now() + INTERVAL '1 day' END"
        ))
        .await;
        let turn = yard.database.claim_bot_turn().await.unwrap().unwrap();
        assert_eq!(turn.user_id, user);
        turn
    }

    async fn act(db: &Database, turn: BotTurn, kind: &str) {
        let choice = consider(db, &turn)
            .await
            .unwrap()
            .expect("expected an alliance action");
        let plan = choice.plan();
        assert_eq!(plan.kind, kind);
        // Even with the capability, no social order can run outside a plan.
        assert!(choice.act(db, &turn).await.is_err());
        assert!(db.plan_bot_turn(&turn, &plan).await.unwrap());
        choice.act(db, &turn).await.unwrap();
        assert!(choice.act(db, &turn).await.is_err());
        db.close_bot_turn(&turn, None).await.unwrap();
        turn.finish(None).await.unwrap();
    }

    #[tokio::test]
    async fn society_requires_explicit_capabilities_and_recovers_interrupted_foundation() {
        let yard = Yard::create().await;
        let db = &yard.database;
        let bots = yard.bots(2, None, 6).await;
        let (founder, applicant) = (bots[0], bots[1]);
        let turn = claim(&yard, founder).await;
        assert!(consider(db, &turn).await.unwrap().is_none());
        turn.finish(None).await.unwrap();
        yard.run(&format!(
            "UPDATE config_parameters SET current_value = '100' WHERE parameter_key = 'alliance.creation_cost';
             UPDATE planets SET crystal = 1000 WHERE user_id = {founder};
             UPDATE bots SET capabilities = jsonb_build_object('alliance_create', user_id = {founder},
                    'alliance_join', user_id = {applicant})"
        )).await;
        let turn = claim(&yard, founder).await;
        let choice = consider(db, &turn).await.unwrap().unwrap();
        assert_eq!(choice.plan().kind, "alliance_create");
        assert!(choice.act(db, &turn).await.is_err());
        assert!(db.plan_bot_turn(&turn, &choice.plan()).await.unwrap());
        choice.act(db, &turn).await.unwrap();
        drop(turn);
        yard.run("UPDATE bot_turns SET created_at = now() - INTERVAL '2 hours'")
            .await;
        let turn = claim(&yard, founder).await;
        assert!(consider(db, &turn).await.unwrap().is_none());
        turn.finish(None).await.unwrap();
        assert_eq!(
            yard.number("SELECT COUNT(*) FROM bot_turns WHERE state = 'done'")
                .await,
            1
        );
        assert_eq!(yard.number("SELECT COUNT(*) FROM alliances").await, 1);
        let id = db.alliance_home(founder).await.unwrap().profile.id;
        act(db, claim(&yard, applicant).await, "alliance_apply").await;
        assert_eq!(db.alliance_applications(founder).await.unwrap().len(), 1);
        let waiting = claim(&yard, applicant).await;
        assert!(consider(db, &waiting).await.unwrap().is_none());
        waiting.finish(None).await.unwrap();
        act(db, claim(&yard, founder).await, "alliance_accept").await;
        assert_eq!(db.alliance_home(applicant).await.unwrap().profile.id, id);
        yard.run(&format!(
            "UPDATE bots SET state = 'removing' WHERE user_id = {founder}"
        ))
        .await;
        let turn = claim(&yard, founder).await;
        assert!(db.remove_bot_step(&turn).await.unwrap());
        turn.finish(None).await.unwrap();
        assert_eq!(
            db.alliance_home(applicant)
                .await
                .unwrap()
                .profile
                .founder_id,
            applicant
        );
    }

    #[tokio::test]
    async fn society_needs_an_invitation_before_joining_a_human_led_alliance() {
        let yard = Yard::create().await;
        let db = &yard.database;
        let bot = yard.bots(1, None, 6).await[0];
        let founder = yard.person("Navigator").await;
        yard.run("UPDATE config_parameters SET current_value = '0' WHERE parameter_key = 'alliance.creation_cost';
                  UPDATE bots SET capabilities = jsonb_build_object('alliance_join', true)").await;
        let group = db
            .found_alliance(
                founder.id,
                &AllianceFoundInput {
                    name: "Rising Sun".into(),
                    tag: "SUN".into(),
                    description: String::new(),
                    planet_id: founder.planet_id,
                },
            )
            .await
            .unwrap();
        let turn = claim(&yard, bot).await;
        assert!(consider(db, &turn).await.unwrap().is_none());
        let username = db.own_account(bot).await.unwrap().unwrap().username;
        db.invite_to_alliance(founder.id, &username).await.unwrap();
        act(db, turn, "alliance_join").await;
        assert_eq!(db.alliance_home(bot).await.unwrap().profile.id, group);
    }
}
