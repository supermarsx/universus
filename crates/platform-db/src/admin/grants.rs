//! What a change of staff is worth to somebody, and the rules that follow from it
//! (ACT-020 to ACT-023): restricted self-grants, no household grants, a second
//! person for much Dark Matter, and nobody gains from a price they set.

use platform_auth::Permission;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_postgres::types::Json;
use tokio_postgres::GenericClient;

use super::{Done, GameRewardChange, PaymentChange, PromotionChange, PromotionGives, Work};
use crate::{Database, PromotionCodeInput, StaffChange, StaffError, StaffTarget};

/// A request that nobody decided in this time has to be made again.
pub(super) const WAITING_DAYS: i32 = 7;

/// Who has something from a change. Every change says so, or the program does not
/// compile: `StaffChange::worth` names each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worth {
    /// Nobody gets anything.
    Nothing,
    /// The player who receives the benefit.
    Player,
    /// Whoever buys or earns it later. Whoever set it does not.
    Price,
    /// All players of a universe alike, such as the speed of the game.
    Everybody,
}

/// Dark Matter that a change gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Amount {
    dark_matter: i64,
    is_open_ended: bool,
}

impl Amount {
    pub(super) fn once(dark_matter: i64) -> Option<Self> {
        (dark_matter > 0).then_some(Self {
            dark_matter,
            is_open_ended: false,
        })
    }

    /// For everybody who reaches it. That always needs a second person.
    pub(super) fn for_everybody(dark_matter: i64) -> Option<Self> {
        Self::once(dark_matter).map(|amount| Self {
            is_open_ended: true,
            ..amount
        })
    }
}

/// A change that can wait for a second person, as it is stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Kept {
    ShopGrant {
        user_id: i32,
        code: String,
        cosmetic: bool,
        planet_id: Option<i32>,
        expected_price: i32,
        snapshot: Value,
    },
    DarkMatter {
        user_id: i32,
        amount: i32,
    },
    Reward(GameRewardChange),
    Code(PromotionCodeInput),
}

impl Kept {
    fn of(change: &StaffChange, preview: &Value) -> Option<Self> {
        match change {
            StaffChange::ShopGrant {
                user_id,
                code,
                cosmetic,
                planet_id,
                expected_price,
            } => Some(Self::ShopGrant {
                user_id: *user_id,
                code: code.clone(),
                cosmetic: *cosmetic,
                planet_id: *planet_id,
                expected_price: *expected_price,
                snapshot: preview["after"]["item"].clone(),
            }),
            StaffChange::AdjustDarkMatter { user_id, amount } => Some(Self::DarkMatter {
                user_id: *user_id,
                amount: *amount,
            }),
            StaffChange::Reward(change) => {
                let mut saved = change.clone();
                if let GameRewardChange::SetEventEnabled { revision, .. } = &mut saved {
                    // A second approval for an earlier schedule state may not undo a later pause.
                    *revision = Some(i32::try_from(preview["before"]["revision"].as_i64()?).ok()?);
                }
                Some(Self::Reward(saved))
            }
            StaffChange::Promotion(PromotionChange::Code(input)) => Some(Self::Code(input.clone())),
            _ => None,
        }
    }

    fn into_change(self) -> StaffChange {
        match self {
            Self::ShopGrant {
                user_id,
                code,
                cosmetic,
                planet_id,
                expected_price,
                ..
            } => StaffChange::ShopGrant {
                user_id,
                code,
                cosmetic,
                planet_id,
                expected_price,
            },
            Self::DarkMatter { user_id, amount } => {
                StaffChange::AdjustDarkMatter { user_id, amount }
            }
            Self::Reward(change) => StaffChange::Reward(change),
            Self::Code(input) => StaffChange::Promotion(PromotionChange::Code(input)),
        }
    }
}

impl StaffChange {
    /// Player sheet operations only. Staff roles, account security, payment
    /// disputes and reviews of one's own sanctions are separate workflows.
    pub(super) fn is_player_edit(&self) -> bool {
        matches!(
            self,
            Self::LeaderboardVisibility { .. }
                | Self::AdjustResources { .. }
                | Self::AdjustUnits { .. }
                | Self::AdjustDarkMatter { .. }
                | Self::SetResearch { .. }
                | Self::SetPlanet { .. }
                | Self::SetBuilding { .. }
                | Self::QueueBuilding { .. }
                | Self::CancelBuilding { .. }
                | Self::MovePlanet { .. }
                | Self::RecallFleet { .. }
                | Self::RetryFleet { .. }
                | Self::SendFleetHome { .. }
                | Self::ShopGrant { .. }
                | Self::Reward(GameRewardChange::Give { .. })
        )
    }

    /// Without a wildcard, so that a new change cannot be forgotten.
    pub const fn worth(&self) -> Worth {
        match self {
            Self::LeaderboardVisibility { .. }
            | Self::AdjustResources { .. }
            | Self::AdjustUnits { .. }
            | Self::SetResearch { .. }
            | Self::SetPlanet { .. }
            | Self::SetBuilding { .. }
            | Self::QueueBuilding { .. }
            | Self::CancelBuilding { .. }
            | Self::ShopGrant { .. }
            | Self::AdjustDarkMatter { .. }
            | Self::MovePlanet { .. }
            | Self::RecallFleet { .. }
            | Self::RetryFleet { .. }
            | Self::SendFleetHome { .. }
            | Self::RefundOrder { .. } => Worth::Player,
            Self::Reward(change) => match change {
                GameRewardChange::Give { .. } => Worth::Player,
                GameRewardChange::Achievement { .. }
                | GameRewardChange::SetAchievementsActive { .. }
                | GameRewardChange::CreateEvent(_)
                | GameRewardChange::SetEventEnabled { enabled: true, .. }
                | GameRewardChange::CreateSeason(_) => Worth::Price,
                GameRewardChange::SetEventEnabled { enabled: false, .. } => Worth::Nothing,
                GameRewardChange::CancelEvent { .. } | GameRewardChange::CancelSeason { .. } => {
                    Worth::Nothing
                }
            },
            // The one who asked is looked at as well, when it is decided.
            Self::DecideGrant { .. } => Worth::Player,
            Self::Payment(change) => match change {
                PaymentChange::Refund { .. } | PaymentChange::Review { .. } => Worth::Player,
                PaymentChange::Pack(_) | PaymentChange::PremiumItem { .. } => Worth::Price,
                PaymentChange::Limit(_) => Worth::Everybody,
                PaymentChange::ResolveDifference { .. } | PaymentChange::Settings(_) => {
                    Worth::Nothing
                }
            },
            Self::Promotion(change) => match change {
                PromotionChange::RefundCosmetic { .. } => Worth::Player,
                PromotionChange::Code(_)
                | PromotionChange::Sale { .. }
                | PromotionChange::Cosmetic(_)
                | PromotionChange::Matrix { .. } => Worth::Price,
                PromotionChange::AttemptLimit { .. } => Worth::Nothing,
            },
            Self::SetUniverseSetting { .. }
            | Self::ResetUniverseSetting { .. }
            | Self::ResetUniverseSettingCategory { .. }
            | Self::SetSetting { .. }
            | Self::ResetSetting { .. }
            | Self::ResetSettingCategory { .. }
            | Self::RestoreSetting { .. }
            | Self::PublishNotice { .. }
            | Self::WithdrawNotice { .. }
            | Self::CreateUniverse { .. }
            | Self::ChangeUniverse { .. }
            | Self::EndMaintenance { .. } => Worth::Everybody,
            Self::AnswerSupport { .. }
            | Self::PasswordRecovery { .. }
            | Self::VerifyEmail { .. }
            | Self::Ban { .. }
            | Self::Unban { .. }
            | Self::Warn { .. }
            | Self::Mute { .. }
            | Self::Unmute { .. }
            | Self::SetChatSlowMode { .. }
            | Self::ClearChat { .. }
            | Self::DeleteChatLine { .. }
            | Self::AssignCase { .. }
            | Self::NoteCase { .. }
            | Self::DecideCase { .. }
            | Self::OpenIncident { .. }
            | Self::UpdateIncident { .. }
            | Self::StartView { .. }
            | Self::EndView { .. }
            | Self::UniverseAntiabuseRule { .. }
            | Self::SetAntiabuseRule { .. }
            | Self::ResetAntiabuseRule { .. }
            | Self::JudgeFinding { .. }
            | Self::ReleaseRuleBan { .. }
            | Self::DecideAppeal { .. }
            | Self::Ads(_)
            | Self::Shards(_)
            | Self::CreateBots { .. }
            | Self::ConfigureBot { .. }
            | Self::PauseBots { .. }
            | Self::RemoveBots { .. } => Worth::Nothing,
        }
    }

    async fn amount(&self, work: &Work<'_>) -> Result<Option<Amount>, StaffError> {
        Ok(match self {
            Self::ShopGrant {
                expected_price,
                code,
                ..
            } => {
                if *expected_price <= 0
                    || code.is_empty()
                    || code.len() > 100
                    || code.trim() != code
                {
                    return Err(StaffError::Invalid("input"));
                }
                Amount::once(i64::from(*expected_price))
            }
            Self::AdjustDarkMatter { amount, .. } => Amount::once((*amount).into()),
            Self::Reward(change) => change.amount(work).await?,
            Self::Promotion(PromotionChange::Code(PromotionCodeInput {
                gives: PromotionGives::DarkMatter(amount),
                max_uses,
                active: true,
                ..
            })) => match max_uses {
                Some(uses) => Amount::once(i64::from(*amount) * i64::from(*uses)),
                None => Amount::for_everybody((*amount).into()),
            },
            _ => None,
        })
    }
}

pub(super) async fn deliver_shop(
    work: &Work<'_>,
    user_id: i32,
    code: &str,
    cosmetic: bool,
    planet_id: Option<i32>,
    expected_price: i32,
) -> Result<Done, StaffError> {
    if work.actor.session_id().is_none() || work.actor.is_mcp() {
        return Err(StaffError::PermissionDenied);
    }
    // Serialize across different staff members too. The grant row changes to
    // approved in this transaction, before the next reviewer acquires the lock.
    work.transaction
        .execute(
            "SELECT pg_advisory_xact_lock(hashtextextended('staff_shop ' || $1::INTEGER,0))",
            &[&user_id],
        )
        .await?;
    if work
        .transaction
        .query_opt(
            "SELECT 1 FROM staff_grants WHERE player_id=$1 AND action='player.shop_grant'
           AND status='approved' AND decided_at>now()-interval '24 hours'
           AND change->'ShopGrant'->>'code'=$2 AND change->'ShopGrant'->>'cosmetic'=$3 LIMIT 1",
            &[&user_id, &code, &cosmetic.to_string()],
        )
        .await?
        .is_some()
    {
        return Err(StaffError::Conflict("shop_grant_recent"));
    }
    let item = crate::premium::staff_shop_grant(
        work.transaction,
        user_id,
        code,
        cosmetic,
        planet_id,
        expected_price,
    )
    .await
    .map_err(|err| match err {
        crate::PremiumShopError::Database(msg) => StaffError::Database(msg),
        crate::PremiumShopError::NotFound(_) => StaffError::NotFound,
        crate::PremiumShopError::Invalid(what) => StaffError::Invalid(what),
        crate::PremiumShopError::Conflict(what) => StaffError::Conflict(what),
        _ => StaffError::Conflict("shop_grant_unavailable"),
    })?;
    super::tell_player(
        work.transaction,
        user_id,
        "shop_granted",
        json!({"code":code,"cosmetic":cosmetic,"planetId":planet_id}),
    )
    .await?;
    Ok(Done::new(Value::Null, item))
}

/// Lets a change happen, or stores it until a second person has decided. `None`
/// for go on.
pub(super) async fn admit(
    work: &Work<'_>,
    change: &StaffChange,
    target: &StaffTarget,
) -> Result<Option<Done>, StaffError> {
    let Some(amount) = change.amount(work).await? else {
        return Ok(None);
    };
    // Two requests of one person at the same moment are counted one after the other.
    work.transaction
        .execute(
            "SELECT pg_advisory_xact_lock(hashtextextended('staff_grants ' || $1::INTEGER, 0))",
            &[&work.staff_id],
        )
        .await?;
    let fits: bool = work
        .transaction
        .query_one(
            "SELECT NOT $3::BOOLEAN AND $2::BIGINT + COALESCE((
                        SELECT SUM(dark_matter)::BIGINT FROM staff_grants
                        WHERE requested_by = $1 AND status = 'done'
                          AND created_at > now() - INTERVAL '24 hours'), 0) <= daily_grant_limit
                    AS fits
             FROM staff_security_settings",
            &[&work.staff_id, &amount.dark_matter, &amount.is_open_ended],
        )
        .await?
        .get("fits");
    // A grant of a shop item always has a separate review, even below the daily limit.
    let fits = fits && !matches!(change, StaffChange::ShopGrant { .. });
    let mut preview = Value::Null;
    if !fits {
        // Whether they still have the right is only known where their account is.
        if work.actor.home_shard_id().is_some() {
            return Err(StaffError::Conflict("grant_limit_elsewhere"));
        }
        // Done and undone, so that nothing waits that could never happen.
        work.transaction.batch_execute("SAVEPOINT asked").await?;
        let done = Box::pin(change.apply(work)).await?;
        work.transaction
            .batch_execute("ROLLBACK TO SAVEPOINT asked")
            .await?;
        preview = json!({ "before": done.before, "after": done.after });
    }
    let kept = (!fits).then(|| Kept::of(change, &preview)).flatten();
    if !fits && kept.is_none() {
        return Err(StaffError::Database(format!(
            "{} cannot wait for a second person",
            change.name()
        )));
    }
    let id: i64 = work
        .transaction
        .query_one(
            "INSERT INTO staff_grants (requested_by, universe_id, player_id, action, permission,
                                       change, dark_matter, is_open_ended, reason, status)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     CASE WHEN $6::JSONB IS NULL THEN 'done' ELSE 'waiting' END)
             RETURNING id",
            &[
                &work.staff_id,
                &target.universe_id(),
                &target.player_id(),
                &change.name(),
                &change.permission().as_str(),
                &kept.map(Json),
                &amount.dark_matter,
                &amount.is_open_ended,
                &work.reason,
            ],
        )
        .await?
        .get("id");
    if fits {
        return Ok(None);
    }
    Ok(Some(Done {
        before: Value::Null,
        after: json!({ "grantId": id, "darkMatter": amount.dark_matter, "asked": preview }),
        answer: json!({ "waiting": true, "grantId": id }),
    }))
}

/// What somebody asked for and a second person decides.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AskedGrant {
    pub(super) change: StaffChange,
    pub(super) requested_by: i32,
    reason: String,
}

impl Database {
    pub(super) async fn asked_grant(&self, grant_id: i64) -> Result<AskedGrant, StaffError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT requested_by, change, reason FROM staff_grants
                 WHERE id = $1 AND change IS NOT NULL",
                &[&grant_id],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        let kept: Json<Kept> = row.try_get("change")?;
        Ok(AskedGrant {
            change: kept.0.into_change(),
            requested_by: row.get("requested_by"),
            reason: row.get("reason"),
        })
    }

    /// What waits, and what was given or decided in the last 30 days. The caller
    /// shows only what the reader may see.
    pub async fn staff_grants(&self) -> Result<Vec<StaffGrantRow>, StaffError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT given.id, given.requested_by, asked.username::TEXT AS requested_by_name,
                        given.universe_id, given.player_id, player.username::TEXT AS player_name,
                        given.action, given.permission, given.change, given.dark_matter,
                        given.is_open_ended, given.reason,
                        CASE WHEN given.status = 'waiting'
                                  AND given.created_at < now() - make_interval(days => $1)
                             THEN 'expired' ELSE given.status END AS state,
                        unix_seconds(given.created_at) AS created_at,
                        given.decided_by, second.username::TEXT AS decided_by_name,
                        unix_seconds(given.decided_at) AS decided_at, given.decision_reason,
                        COALESCE(
                            (SELECT code FROM achievements WHERE id = COALESCE(
                                given.change #>> '{Reward,Give,gift,Achievement}',
                                given.change #>> '{Reward,Achievement,id}')::INTEGER),
                            (SELECT code FROM badges
                             WHERE id = (given.change #>> '{Reward,Give,gift,Badge}')::INTEGER),
                            (SELECT code FROM rewards
                             WHERE id = (given.change #>> '{Reward,Give,gift,Reward}')::INTEGER)
                        ) AS entry_code
                     FROM staff_grants AS given
                     LEFT JOIN users AS asked ON asked.id = given.requested_by
                     LEFT JOIN users AS second ON second.id = given.decided_by
                     LEFT JOIN users AS player ON player.id = given.player_id
                     WHERE given.created_at > now() - INTERVAL '30 days'
                     ORDER BY given.status = 'waiting' DESC, given.created_at DESC, given.id DESC
                     LIMIT 200",
                &[&WAITING_DAYS],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| StaffGrantRow {
                id: row.get("id"),
                requested_by: row.get("requested_by"),
                requested_by_name: row.get("requested_by_name"),
                universe_id: row.get("universe_id"),
                player_id: row.get("player_id"),
                player_name: row.get("player_name"),
                action: row.get("action"),
                permission: row.get("permission"),
                change: row.get("change"),
                entry_code: row.get("entry_code"),
                dark_matter: row.get("dark_matter"),
                is_open_ended: row.get("is_open_ended"),
                reason: row.get("reason"),
                state: row.get("state"),
                created_at_unix: row.get("created_at"),
                decided_by: row.get("decided_by"),
                decided_by_name: row.get("decided_by_name"),
                decided_at_unix: row.get("decided_at"),
                decision_reason: row.get("decision_reason"),
            })
            .collect())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StaffGrantRow {
    pub id: i64,
    pub requested_by: i32,
    pub requested_by_name: Option<String>,
    pub universe_id: Option<i64>,
    pub player_id: Option<i32>,
    pub player_name: Option<String>,
    pub action: String,
    /// The right that the change itself needs, also from whoever approves it.
    pub permission: String,
    /// What was asked for. `None` for what was given at once.
    pub change: Option<Value>,
    /// The code of the achievement, badge or reward that was asked for. A
    /// reward has that of its achievement.
    pub entry_code: Option<String>,
    pub dark_matter: i64,
    pub is_open_ended: bool,
    pub reason: String,
    /// done, waiting, approved, refused or expired.
    pub state: String,
    pub created_at_unix: i64,
    pub decided_by: Option<i32>,
    pub decided_by_name: Option<String>,
    pub decided_at_unix: Option<i64>,
    pub decision_reason: Option<String>,
}

/// The second person says yes or no. The rules for the target were checked for
/// them already; here it is about the one who asked, and about the two of them.
pub(super) async fn decide(
    work: &Work<'_>,
    grant_id: i64,
    asked: &AskedGrant,
    approve: bool,
    single_shard: bool,
) -> Result<Done, StaffError> {
    let row = work
        .transaction
        .query_opt(
            "SELECT status, permission, universe_id, player_id, dark_matter, change,
                    created_at < now() - make_interval(days => $2) AS is_late
             FROM staff_grants WHERE id = $1 FOR UPDATE",
            &[&grant_id, &WAITING_DAYS],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
    if row.get::<_, String>("status") != "waiting" {
        return Err(StaffError::Conflict("grant_decided"));
    }
    if row.get("is_late") {
        return Err(StaffError::Conflict("grant_expired"));
    }
    // The list is advisory. Recheck at decision time with the grant locked.
    // StaffAction already requires recent browser proof and checks the target.
    let own = asked.requested_by == work.staff_id;
    if own {
        if !approve
            || !single_shard
            || work.actor.session_id().is_none()
            || work.actor.home_shard_id().is_some()
            || !work
                .transaction
                .query_one("SELECT sole_staff_admin($1)", &[&work.staff_id])
                .await?
                .get::<_, bool>(0)
        {
            return Err(StaffError::Conflict("grant_second_person"));
        }
    } else if same_household(&**work.transaction, work.staff_id, asked.requested_by).await? {
        return Err(StaffError::Conflict("grant_second_person"));
    }
    let mut done = Done::new(
        json!({ "status": "waiting" }),
        json!({ "grantId": grant_id, "approved": approve }),
    );
    if own {
        done.after["soleAdmin"] = json!(true);
    }
    if approve {
        let player: Option<i32> = row.get("player_id");
        let state = work
            .transaction
            .query_one(
                "SELECT staff_can($1, $2, $3)
                        AND ($4::INTEGER IS NULL
                             OR ($1 <> $4 AND NOT same_household($1, $4) AND staff_outranks($1, $4, $2))
                             OR ($1 = $4 AND $5 AND EXISTS (
                                SELECT 1 FROM staff_role_grants g JOIN roles r ON r.id = g.role_id
                                WHERE g.user_id = $1 AND r.protected AND r.name IN ('superadmin','admin')
                                  AND g.universe_id IS NULL AND (g.expires_at IS NULL OR g.expires_at > now())
                             )))
                        AS may_still,
                        EXISTS (SELECT 1 FROM users
                                WHERE id = $4 AND privacy_erased_at IS NOT NULL) AS is_erased",
                &[
                    &asked.requested_by,
                    &row.get::<_, Option<i64>>("universe_id"),
                    &row.get::<_, String>("permission"),
                    &player,
                    &asked.change.is_player_edit(),
                ],
            )
            .await?;
        // A ban can be lifted, so a banned player is still there.
        if state.get("is_erased") {
            return Err(StaffError::NotFound);
        }
        if !state.get::<_, bool>("may_still") {
            return Err(StaffError::Conflict("requester_lost_access"));
        }
        let given = Work {
            transaction: work.transaction,
            actor: work.actor,
            staff_id: asked.requested_by,
            approved_by: (!own).then_some(work.staff_id),
            reason: &asked.reason,
        };
        let result = Box::pin(asked.change.apply(&given)).await?;
        if matches!(asked.change, StaffChange::ShopGrant { .. }) {
            let saved: Value = row.get("change");
            if saved["ShopGrant"]["snapshot"].is_null()
                || saved["ShopGrant"]["snapshot"] != result.after["item"]
            {
                return Err(StaffError::Conflict("price_changed"));
            }
        }
        done.before["change"] = result.before;
        done.after["change"] = result.after;
    }
    work.transaction
        .execute(
            "UPDATE staff_grants SET status = CASE WHEN $2 THEN 'approved' ELSE 'refused' END,
                    decided_by = $3, decided_at = now(), decision_reason = $4
             WHERE id = $1",
            &[&grant_id, &approve, &work.staff_id, &work.reason],
        )
        .await?;
    Ok(done)
}

pub(super) const DECIDE: Permission = Permission::PaymentsRefund;

async fn same_household(
    client: &impl GenericClient,
    one: i32,
    other: i32,
) -> Result<bool, StaffError> {
    Ok(client
        .query_one("SELECT same_household($1, $2)", &[&one, &other])
        .await?
        .get(0))
}

/// Writes down who made something cheaper or gave it away.
pub(super) async fn set_price(work: &Work<'_>, kind: &str, thing: &str) -> Result<(), StaffError> {
    let people: Vec<i32> = [Some(work.staff_id), work.approved_by]
        .into_iter()
        .flatten()
        .collect();
    work.transaction
        .execute(
            "INSERT INTO staff_prices (kind, thing, staff_id)
             SELECT $1, $2, person FROM unnest($3::INTEGER[]) AS person
             ON CONFLICT (kind, thing, staff_id) DO UPDATE SET set_at = now()",
            &[&kind, &thing, &people],
        )
        .await?;
    Ok(())
}

/// Whether this player, or somebody of the same household, set the price or the
/// reward. The shop and the rewards ask before they give anything.
pub(crate) async fn is_own_price(
    client: &impl GenericClient,
    user_id: i32,
    kind: &str,
    thing: &str,
) -> Result<bool, tokio_postgres::Error> {
    Ok(client
        .query_one(
            "SELECT gains_from_own_price($1, $2, $3)",
            &[&user_id, &kind, &thing],
        )
        .await?
        .get(0))
}
