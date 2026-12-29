//! What staff can do to the game (ACT-001 to ACT-019).
//!
//! [`Database::staff_change`] is the only way in. It checks the permission and
//! the rank, runs the change through the functions the game itself uses, tells
//! the player, and writes the audit entry, all in one transaction. A request
//! that arrives twice acts once.

mod ads;
mod anticheat;
mod bans;
mod bots;
mod building_orders;
mod cases;
mod events;
mod figures;
mod fleets;
mod grants;
mod holdings;
mod mutes;
mod payments;
mod planet_metadata;
mod platform;
mod players;
mod promotions;
mod rewards;
mod settings;
mod shards;
mod small_groups;
mod support;
mod views;

use std::collections::BTreeMap;

use game_antiabuse::{Rule, RuleKey};
use game_universe::UniverseState;
use platform_auth::Permission;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

pub use ads::*;
pub use bans::*;
pub use bots::*;
pub use cases::*;
pub use events::TimedPlayerEvent;
pub use figures::*;
pub(crate) use grants::is_own_price;
pub use grants::{StaffGrantRow, Worth};
pub use payments::*;
pub use planet_metadata::StaffPlanetMetadata;
pub use platform::*;
pub use players::*;
pub use promotions::*;
pub use rewards::*;
pub use settings::*;
pub use shards::*;
pub use small_groups::SMALLEST_GROUP;
pub use support::SupportInput;
pub use views::*;

use crate::rbac::without_secrets;
use crate::{
    notify, Database, FleetWriteError, GameplayCompletionKind, GameplayWriteError,
    NotificationInput, NotifyError, StaffAction, StaffActionSpec, StaffActor, StaffError,
    StaffTarget, UniverseChange, UniverseCreateInput,
};

const ATTEMPTS: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaffPlace {
    Planet(i32),
    Moon(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseDecision {
    NoAction,
    Warned,
    Muted,
    Banned,
    Removed,
}

impl CaseDecision {
    pub const ALL: [Self; 5] = [
        Self::NoAction,
        Self::Warned,
        Self::Muted,
        Self::Banned,
        Self::Removed,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoAction => "no_action",
            Self::Warned => "warned",
            Self::Muted => "muted",
            Self::Banned => "banned",
            Self::Removed => "removed",
        }
    }
}

/// One change by a staff member. Everything that decides what happens is in
/// here, because a repeated request is recognized by its content.
#[derive(Debug, Clone, PartialEq)]
pub enum StaffChange {
    AnswerSupport {
        id: i64,
        universe_id: i64,
        status: String,
        response: String,
    },
    PasswordRecovery {
        user_id: i32,
        address: EmailConfirmation,
        require: Option<bool>,
    },
    LeaderboardVisibility {
        user_id: i32,
        universe_id: i64,
        hidden: bool,
    },
    VerifyEmail {
        user_id: i32,
        address: EmailConfirmation,
    },
    /// Replaces a ban in force. `None` is for good.
    Ban {
        user_id: i32,
        ends_at_unix: Option<i64>,
        case_id: Option<i64>,
    },
    Unban {
        user_id: i32,
    },
    /// The reason is what the player reads.
    Warn {
        user_id: i32,
        case_id: Option<i64>,
    },
    /// Writing in the chat, in one channel or (`None`) in all. It replaces the
    /// mute in force there. `ends_at_unix` of `None` is for good.
    Mute {
        user_id: i32,
        channel_id: Option<i32>,
        ends_at_unix: Option<i64>,
    },
    Unmute {
        user_id: i32,
        channel_id: Option<i32>,
    },
    SetChatSlowMode {
        universe_id: i64,
        channel_id: i32,
        seconds: i32,
    },
    ClearChat {
        universe_id: i64,
        channel_id: i32,
        through_id: i64,
    },
    DeleteChatLine {
        line_id: i64,
    },
    /// Amounts to add; negative ones are taken away.
    AdjustResources {
        user_id: i32,
        place: StaffPlace,
        metal: i64,
        crystal: i64,
        deuterium: i64,
    },
    /// Units to add by their key; negative ones are taken away.
    AdjustUnits {
        user_id: i32,
        place: StaffPlace,
        units: BTreeMap<String, i64>,
    },
    SetResearch {
        user_id: i32,
        technology: String,
        expected_level: i32,
        level: i32,
    },
    SetPlanet {
        user_id: i32,
        planet_id: i32,
        expected: StaffPlanetMetadata,
        metadata: StaffPlanetMetadata,
    },
    SetBuilding {
        user_id: i32,
        place: StaffPlace,
        building: String,
        level: i32,
    },
    QueueBuilding {
        user_id: i32,
        place: StaffPlace,
        building: String,
        level: i32,
    },
    CancelBuilding {
        user_id: i32,
        place: StaffPlace,
        order_id: i32,
    },
    ShopGrant {
        user_id: i32,
        code: String,
        cosmetic: bool,
        planet_id: Option<i32>,
        expected_price: i32,
    },
    AdjustDarkMatter {
        user_id: i32,
        amount: i32,
    },
    MovePlanet {
        planet_id: i32,
        galaxy: i32,
        system: i32,
        position: i32,
    },
    RecallFleet {
        fleet_id: i32,
    },
    /// Lets the next pass try a fleet that waits after a failure.
    RetryFleet {
        fleet_id: i32,
    },
    /// Gives up the mission of a fleet that keeps failing.
    SendFleetHome {
        fleet_id: i32,
    },
    RefundOrder {
        kind: GameplayCompletionKind,
        order_id: i32,
    },
    /// `None` puts the case back into the queue.
    AssignCase {
        case_id: i64,
        staff_id: Option<i32>,
    },
    NoteCase {
        case_id: i64,
        note: String,
    },
    DecideCase {
        case_id: i64,
        decision: CaseDecision,
    },
    SetUniverseSetting {
        universe_id: i64,
        key: String,
        value: String,
    },
    ResetUniverseSetting {
        universe_id: i64,
        key: String,
    },
    ResetUniverseSettingCategory {
        universe_id: i64,
        category: String,
    },
    SetSetting {
        key: String,
        value: String,
    },
    ResetSetting {
        key: String,
    },
    ResetSettingCategory {
        category: String,
    },
    /// Back to the value before this change.
    RestoreSetting {
        change_id: i64,
    },
    PublishNotice {
        universe_id: i64,
        text: game_universe::LocalizedText,
        player_ids: Vec<i32>,
        mode: String,
    },
    WithdrawNotice {
        universe_id: i64,
        notice_id: i64,
    },
    CreateUniverse {
        name: String,
        description: String,
        play_hours: Value,
        speed: i64,
        registration_open: bool,
        seed: Option<i64>,
    },
    ChangeUniverse {
        universe_id: i64,
        change: UniverseChange,
    },
    /// Only ends maintenance; it never opens a closed universe.
    EndMaintenance {
        universe_id: i64,
    },
    OpenIncident {
        incident: IncidentInput,
    },
    UpdateIncident {
        incident_id: i32,
        incident: IncidentInput,
    },
    /// See the game as this player for a quarter of an hour (ACT-011).
    StartView {
        user_id: i32,
    },
    EndView {
        view_id: i64,
    },
    /// The shop and payments with money.
    Payment(PaymentChange),
    /// An anti-cheat rule as it is to be. Its version is the one it replaces.
    SetAntiabuseRule {
        rule: Rule,
    },
    /// Back to the defaults of the program.
    ResetAntiabuseRule {
        key: RuleKey,
        expected_version: i32,
    },
    UniverseAntiabuseRule {
        universe_id: i64,
        rule: Rule,
        // Present only when reverting to a reviewed global rule.
        reset_to: Option<i32>,
    },
    /// Whether a finding of a rule was a breach.
    JudgeFinding {
        finding_id: i64,
        confirmed: bool,
        /// The person knows that this leads to a ban and wants it.
        and_ban: bool,
    },
    /// Lets the ban happen that confirmed findings of the case lead to.
    ReleaseRuleBan {
        case_id: i64,
    },
    /// The reason is what the player reads.
    DecideAppeal {
        appeal_id: i64,
        accept: bool,
    },
    /// Codes, sales, cosmetics and the Matrix.
    Promotion(PromotionChange),
    /// Achievements, their rewards, and seasons.
    Reward(GameRewardChange),
    /// Review a pending grant (ACT-022).
    DecideGrant {
        grant_id: i64,
        approve: bool,
        /// Supplied by the server router, never by the client.
        single_shard: bool,
    },
    /// Advertising.
    Ads(AdChange),
    /// Draining shards, moving universes, migrations.
    Shards(ShardChange),
    CreateBots {
        universe_id: i64,
        count: i32,
        settings: NewBots,
    },
    /// What is `None` stays as it is.
    ConfigureBot {
        user_id: i32,
        change: BotChange,
    },
    PauseBots {
        scope: BotScope,
        paused: bool,
    },
    /// Out of the game for good, as a deleted account.
    RemoveBots {
        scope: BotScope,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct StaffRequest {
    /// The same for every retry of one request, 8 to 64 characters.
    pub command_id: String,
    pub reason: Option<String>,
    pub change: StaffChange,
}

/// What a change did.
struct Done {
    before: Value,
    after: Value,
    /// For the person who asked.
    answer: Value,
}

impl Done {
    fn new(before: Value, after: Value) -> Self {
        Self {
            before,
            answer: after.clone(),
            after,
        }
    }
}

struct Work<'a> {
    transaction: &'a crate::cached::Transaction<'a>,
    actor: &'a StaffActor,
    staff_id: i32,
    /// Who looked it over, if a second person had to.
    approved_by: Option<i32>,
    /// Trimmed. Empty for the few changes that need none.
    reason: &'a str,
}

impl StaffChange {
    /// Name in the audit log.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::AnswerSupport { .. } => "support.answer",
            Self::PasswordRecovery { .. } => "player.password_recovery",
            Self::LeaderboardVisibility { .. } => "player.leaderboard_visibility",
            Self::VerifyEmail { .. } => "player.email_verified",
            Self::Ban { .. } => "player.ban",
            Self::Unban { .. } => "player.unban",
            Self::Warn { .. } => "player.warn",
            Self::Mute { .. } => "player.mute",
            Self::Unmute { .. } => "player.unmute",
            Self::SetChatSlowMode { .. } => "chat.slow_mode",
            Self::ClearChat { .. } => "chat.clear",
            Self::DeleteChatLine { .. } => "chat.delete_line",
            Self::AdjustResources { .. } => "player.resources",
            Self::AdjustUnits { .. } => "player.units",
            Self::SetResearch { .. } => "player.research",
            Self::SetPlanet { .. } => "player.planet",
            Self::SetBuilding { .. } => "player.building",
            Self::QueueBuilding { .. } => "player.building.queue",
            Self::CancelBuilding { .. } => "player.building.cancel",
            Self::ShopGrant { .. } => "player.shop_grant",
            Self::AdjustDarkMatter { .. } => "player.dark_matter",
            Self::MovePlanet { .. } => "planet.move",
            Self::RecallFleet { .. } => "fleet.recall",
            Self::RetryFleet { .. } => "fleet.retry",
            Self::SendFleetHome { .. } => "fleet.send_home",
            Self::RefundOrder { .. } => "order.refund",
            Self::AssignCase { .. } => "case.assign",
            Self::NoteCase { .. } => "case.note",
            Self::DecideCase { .. } => "case.decide",
            Self::SetUniverseSetting { .. } => "setting.set",
            Self::ResetUniverseSetting { .. } => "setting.reset",
            Self::ResetUniverseSettingCategory { .. } => "setting.reset_category",
            Self::SetSetting { .. } => "setting.set",
            Self::ResetSetting { .. } => "setting.reset",
            Self::ResetSettingCategory { .. } => "setting.reset_category",
            Self::RestoreSetting { .. } => "setting.restore",
            Self::PublishNotice { .. } => "universe.publish",
            Self::WithdrawNotice { .. } => "universe.withdraw",
            Self::CreateUniverse { .. } => "universe.create",
            Self::ChangeUniverse { change, .. } => match change {
                UniverseChange::Rename(_) => "universe.rename",
                UniverseChange::Description(_) => "universe.description",
                UniverseChange::PlayHours(_) => "universe.play_hours",
                UniverseChange::Seed(_) => "universe.seed",
                UniverseChange::Speed { .. } => "universe.speed",
                UniverseChange::SignupPolicy { .. } | UniverseChange::Registration(_) => {
                    "universe.registration"
                }
                UniverseChange::RegistrationReview { .. } => "universe.registration.review",
                UniverseChange::Season { .. } => "universe.season",
                UniverseChange::Access { .. } => "universe.access",
                UniverseChange::IssueInvitation { .. } => "universe.invitation.issue",
                UniverseChange::RevokeInvitation { .. } => "universe.invitation.revoke",
                UniverseChange::Announcement(_) => "universe.announcement",
                UniverseChange::State { .. } => "universe.state",
            },
            Self::EndMaintenance { .. } => "universe.state",
            Self::OpenIncident { .. } => "incident.open",
            Self::UpdateIncident { .. } => "incident.update",
            Self::StartView { .. } => "player.view",
            Self::EndView { .. } => "player.view_end",
            Self::Payment(change) => change.name(),
            Self::UniverseAntiabuseRule {
                reset_to: Some(_), ..
            } => "antiabuse.rule_reset",
            Self::UniverseAntiabuseRule { .. } | Self::SetAntiabuseRule { .. } => {
                "antiabuse.rule_set"
            }
            Self::ResetAntiabuseRule { .. } => "antiabuse.rule_reset",
            Self::JudgeFinding { .. } => "finding.judge",
            Self::ReleaseRuleBan { .. } => "case.release_ban",
            Self::DecideAppeal { .. } => "appeal.decide",
            Self::Promotion(change) => change.name(),
            Self::Reward(change) => change.name(),
            Self::DecideGrant { approve: true, .. } => "grant.approve",
            Self::DecideGrant { approve: false, .. } => "grant.refuse",
            Self::Ads(change) => change.name(),
            Self::Shards(change) => change.name(),
            Self::CreateBots { .. } => "bot.create",
            Self::ConfigureBot { .. } => "bot.configure",
            Self::PauseBots { paused: true, .. } => "bot.pause",
            Self::PauseBots { paused: false, .. } => "bot.resume",
            Self::RemoveBots { .. } => "bot.remove",
        }
    }

    /// For a setting this only says that somebody may change settings at all;
    /// its category decides, see `Database::setting_permission`.
    pub const fn permission(&self) -> Permission {
        match self {
            Self::Ban { .. }
            | Self::Unban { .. }
            | Self::ReleaseRuleBan { .. }
            | Self::DecideAppeal { .. } => Permission::UserBan,
            Self::UniverseAntiabuseRule { .. }
            | Self::SetAntiabuseRule { .. }
            | Self::ResetAntiabuseRule { .. } => Permission::SecurityManage,
            Self::Warn { .. } => Permission::UserWarn,
            Self::Mute { .. } | Self::Unmute { .. } => Permission::UserMute,
            Self::SetChatSlowMode { .. } | Self::ClearChat { .. } | Self::DeleteChatLine { .. } => {
                Permission::ContentModerate
            }
            Self::AdjustResources { .. }
            | Self::AdjustUnits { .. }
            | Self::SetResearch { .. }
            | Self::SetPlanet { .. }
            | Self::SetBuilding { .. }
            | Self::QueueBuilding { .. }
            | Self::CancelBuilding { .. }
            | Self::RefundOrder { .. } => Permission::GameResources,
            Self::ShopGrant { .. } | Self::AdjustDarkMatter { .. } => Permission::PaymentsRefund,
            Self::PasswordRecovery { .. } | Self::VerifyEmail { .. } => Permission::UserVerifyEmail,
            Self::MovePlanet { .. } => Permission::UserWrite,
            Self::RecallFleet { .. } | Self::RetryFleet { .. } | Self::SendFleetHome { .. } => {
                Permission::FleetManage
            }
            Self::AssignCase { .. }
            | Self::NoteCase { .. }
            | Self::DecideCase { .. }
            | Self::JudgeFinding { .. } => Permission::ReportsWrite,
            Self::SetUniverseSetting { .. }
            | Self::ResetUniverseSetting { .. }
            | Self::ResetUniverseSettingCategory { .. }
            | Self::SetSetting { .. }
            | Self::ResetSetting { .. }
            | Self::ResetSettingCategory { .. }
            | Self::RestoreSetting { .. } => Permission::GameConfig,
            Self::AnswerSupport { .. } => Permission::PrivacyManage,
            Self::LeaderboardVisibility { .. }
            | Self::PublishNotice { .. }
            | Self::WithdrawNotice { .. }
            | Self::CreateUniverse { .. }
            | Self::ChangeUniverse { .. }
            | Self::EndMaintenance { .. } => Permission::UniverseManage,
            Self::OpenIncident { .. } | Self::UpdateIncident { .. } => Permission::MonitoringWrite,
            Self::StartView { .. } | Self::EndView { .. } => Permission::UserImpersonate,
            Self::Payment(change) => change.permission(),
            Self::Promotion(change) => change.permission(),
            Self::Reward(change) => change.permission(),
            // Whatever was asked for: it is Dark Matter (ACT-007).
            Self::DecideGrant { .. } => grants::DECIDE,
            Self::Ads(change) => change.permission(),
            Self::Shards(change) => change.permission(),
            Self::CreateBots { .. } => Permission::UniverseGenerateBots,
            Self::ConfigureBot { .. } => Permission::BotConfig,
            Self::PauseBots { .. } | Self::RemoveBots { .. } => Permission::BotManage,
        }
    }

    fn setting(&self) -> Option<settings::SettingOf<'_>> {
        match self {
            Self::SetUniverseSetting { key, .. }
            | Self::ResetUniverseSetting { key, .. }
            | Self::SetSetting { key, .. }
            | Self::ResetSetting { key } => Some(settings::SettingOf::Key(key)),
            Self::ResetUniverseSettingCategory { category, .. }
            | Self::ResetSettingCategory { category } => {
                Some(settings::SettingOf::Category(category))
            }
            Self::RestoreSetting { change_id } => Some(settings::SettingOf::Change(*change_id)),
            _ => None,
        }
    }

    /// Needs a sign-in proof of the last minutes (ADM-009).
    pub const fn is_destructive(&self) -> bool {
        match self {
            Self::AnswerSupport { .. }
            | Self::LeaderboardVisibility { .. }
            | Self::ClearChat { .. }
            | Self::Ban { .. }
            | Self::Unban { .. }
            | Self::AdjustResources { .. }
            | Self::AdjustUnits { .. }
            | Self::SetResearch { .. }
            | Self::SetPlanet { .. }
            | Self::SetBuilding { .. }
            | Self::QueueBuilding { .. }
            | Self::CancelBuilding { .. }
            | Self::ShopGrant { .. }
            | Self::AdjustDarkMatter { .. }
            | Self::PasswordRecovery { .. }
            | Self::VerifyEmail { .. }
            | Self::MovePlanet { .. }
            | Self::SendFleetHome { .. }
            | Self::RefundOrder { .. }
            | Self::StartView { .. }
            | Self::UniverseAntiabuseRule { .. }
            | Self::SetAntiabuseRule { .. }
            | Self::ResetAntiabuseRule { .. }
            | Self::ReleaseRuleBan { .. }
            | Self::DecideAppeal { .. }
            | Self::Shards(_)
            | Self::RemoveBots { .. } => true,
            Self::ChangeUniverse { change, .. } => {
                matches!(
                    change,
                    UniverseChange::State {
                        next: UniverseState::Closed,
                        ..
                    }
                )
            }
            Self::Payment(change) => change.is_destructive(),
            // Each changes prices or what is given away.
            Self::Promotion(_) | Self::Reward(_) | Self::DecideGrant { .. } => true,
            Self::Ads(change) => change.is_destructive(),
            _ => false,
        }
    }

    const fn needs_reason(&self) -> bool {
        !matches!(
            self,
            Self::AssignCase { .. } | Self::NoteCase { .. } | Self::EndView { .. }
        )
    }

    async fn target(&self, database: &Database) -> Result<StaffTarget, StaffError> {
        let client = database.pool.get().await?;
        let owned = |kind: &'static str, id: String, row: Option<tokio_postgres::Row>| {
            let row = row.ok_or(StaffError::NotFound)?;
            Ok(StaffTarget::in_universe(
                row.get("universe_id"),
                kind,
                id,
                row.get("owner_id"),
            ))
        };
        match self {
            Self::AnswerSupport { id, universe_id, .. } => owned("support_case", id.to_string(),
                client.query_opt("SELECT user_id AS owner_id, universe_id FROM support_cases WHERE id=$1 AND universe_id=$2", &[id,universe_id]).await?),
            Self::LeaderboardVisibility {
                user_id,
                universe_id,
                ..
            } => Ok(StaffTarget::player(*universe_id, *user_id)),
            Self::SetResearch { user_id, .. }
            | Self::PasswordRecovery { user_id, .. }
            | Self::VerifyEmail { user_id, .. }
            | Self::Ban { user_id, .. }
            | Self::Unban { user_id }
            | Self::Warn { user_id, .. }
            | Self::Mute { user_id, .. }
            | Self::Unmute { user_id, .. }
            | Self::ShopGrant { user_id, .. }
            | Self::AdjustDarkMatter { user_id, .. }
            | Self::Reward(GameRewardChange::Give { user_id, .. })
            | Self::StartView { user_id } => client
                .query_opt(
                    "SELECT universe_id FROM users
                     WHERE id = $1 AND universe_id > 0 AND privacy_erased_at IS NULL",
                    &[user_id],
                )
                .await?
                .map(|row| StaffTarget::player(row.get("universe_id"), *user_id))
                .ok_or(StaffError::NotFound),
            Self::SetChatSlowMode {
                universe_id,
                channel_id,
                ..
            }
            | Self::ClearChat {
                universe_id,
                channel_id,
                ..
            } => Ok(StaffTarget::in_universe(
                *universe_id,
                "chat_channel",
                *channel_id,
                None,
            )),
            Self::DeleteChatLine { line_id } => {
                let row = client
                    .query_opt(
                        "SELECT channel.universe_id, line.user_id AS owner_id
                         FROM chat_messages AS line
                         JOIN chat_channels AS channel ON channel.id = line.channel_id
                         WHERE line.id = $1::BIGINT",
                        &[line_id],
                    )
                    .await?;
                owned("chat_line", line_id.to_string(), row)
            }
            // The place has to be the player's: a page may be out of date.
            Self::AdjustResources { user_id, place, .. }
            | Self::AdjustUnits { user_id, place, .. }
            | Self::QueueBuilding { user_id, place, .. }
            | Self::CancelBuilding { user_id, place, .. }
            | Self::SetBuilding { user_id, place, .. } => match place {
                StaffPlace::Planet(id) => {
                    let row = client
                        .query_opt(
                            "SELECT universe_id, user_id AS owner_id FROM planets
                             WHERE id = $1 AND user_id = $2",
                            &[id, user_id],
                        )
                        .await?;
                    owned("planet", id.to_string(), row)
                }
                StaffPlace::Moon(id) => {
                    let row = client
                        .query_opt(
                            "SELECT universe_id, user_id AS owner_id FROM moons
                             WHERE id = $1 AND user_id = $2 AND destroyed_at IS NULL",
                            &[id, user_id],
                        )
                        .await?;
                    owned("moon", id.to_string(), row)
                }
            },
            Self::SetPlanet { user_id, planet_id, .. } => {
                let row = client.query_opt(
                    "SELECT universe_id, user_id AS owner_id FROM planets
                     WHERE id = $1 AND user_id = $2",
                    &[planet_id, user_id],
                ).await?;
                owned("planet", planet_id.to_string(), row)
            }
            Self::MovePlanet { planet_id, .. } => {
                let row = client
                    .query_opt(
                        "SELECT universe_id, user_id AS owner_id FROM planets WHERE id = $1",
                        &[planet_id],
                    )
                    .await?;
                owned("planet", planet_id.to_string(), row)
            }
            Self::RecallFleet { fleet_id }
            | Self::RetryFleet { fleet_id }
            | Self::SendFleetHome { fleet_id } => {
                let row = client
                    .query_opt(
                        "SELECT universe_id, user_id AS owner_id FROM fleets WHERE id = $1",
                        &[fleet_id],
                    )
                    .await?;
                owned("fleet", fleet_id.to_string(), row)
            }
            Self::RefundOrder { kind, order_id } => {
                let row = match kind {
                    GameplayCompletionKind::Research => {
                        client
                            .query_opt(
                                "SELECT users.universe_id, users.id AS owner_id
                                 FROM research_queue JOIN users ON users.id = user_id
                                 WHERE research_queue.id = $1",
                                &[order_id],
                            )
                            .await?
                    }
                    GameplayCompletionKind::Building => {
                        client
                            .query_opt(
                                "SELECT users.universe_id, users.id AS owner_id
                                 FROM construction_queue AS queue
                                 LEFT JOIN planets ON planets.id = queue.planet_id
                                 LEFT JOIN moons ON moons.id = queue.moon_id
                                 JOIN users ON users.id = COALESCE(moons.user_id, planets.user_id)
                                 WHERE queue.id = $1",
                                &[order_id],
                            )
                            .await?
                    }
                    GameplayCompletionKind::Shipyard => {
                        client
                            .query_opt(
                                "SELECT users.universe_id, users.id AS owner_id
                                 FROM shipyard_queue AS queue
                                 LEFT JOIN planets ON planets.id = queue.planet_id
                                 LEFT JOIN moons ON moons.id = queue.moon_id
                                 JOIN users ON users.id = COALESCE(moons.user_id, planets.user_id)
                                 WHERE queue.id = $1",
                                &[order_id],
                            )
                            .await?
                    }
                };
                owned("order", format!("{}:{order_id}", kind.table()), row)
            }
            Self::AssignCase { case_id, .. }
            | Self::NoteCase { case_id, .. }
            | Self::DecideCase { case_id, .. }
            | Self::ReleaseRuleBan { case_id } => {
                let row = client
                    .query_opt(
                        "SELECT universe_id, accused_id AS owner_id
                         FROM moderation_cases WHERE id = $1",
                        &[case_id],
                    )
                    .await?;
                owned("case", case_id.to_string(), row)
            }
            Self::SetUniverseSetting {
                universe_id, key, ..
            }
            | Self::ResetUniverseSetting { universe_id, key } => {
                Ok(StaffTarget::in_universe(*universe_id, "setting", key, None))
            }
            Self::ResetUniverseSettingCategory {
                universe_id,
                category,
            } => Ok(StaffTarget::in_universe(
                *universe_id,
                "setting_category",
                category,
                None,
            )),
            Self::SetSetting { key, .. } | Self::ResetSetting { key } => {
                Ok(StaffTarget::platform("setting", key))
            }
            Self::ResetSettingCategory { category } => {
                Ok(StaffTarget::platform("setting_category", category))
            }
            Self::RestoreSetting { change_id } => {
                Ok(StaffTarget::platform("setting_change", change_id))
            }
            Self::PublishNotice { universe_id, .. }
            | Self::WithdrawNotice { universe_id, .. }
            | Self::ChangeUniverse { universe_id, .. }
            | Self::EndMaintenance { universe_id } => Ok(StaffTarget::in_universe(
                *universe_id,
                "universe",
                universe_id,
                None,
            )),
            Self::CreateUniverse { .. } => Ok(StaffTarget::platform("universe", "")),
            Self::OpenIncident { .. } => Ok(StaffTarget::platform("incident", "")),
            Self::UpdateIncident { incident_id, .. } => {
                Ok(StaffTarget::platform("incident", incident_id))
            }
            Self::EndView { view_id } => {
                let row = client
                    .query_opt(
                        "SELECT universe_id, user_id AS owner_id FROM staff_views WHERE id = $1",
                        &[view_id],
                    )
                    .await?;
                owned("view", view_id.to_string(), row)
            }
            Self::Payment(change) => change.target(&**client).await,
            Self::UniverseAntiabuseRule {universe_id,rule,..}=>Ok(StaffTarget::in_universe(*universe_id,"antiabuse_rule",rule.key.as_str(),None)),
            Self::SetAntiabuseRule { rule } => {
                Ok(StaffTarget::platform("antiabuse_rule", rule.key.as_str()))
            }
            Self::ResetAntiabuseRule { key, .. } => {
                Ok(StaffTarget::platform("antiabuse_rule", key.as_str()))
            }
            Self::JudgeFinding { finding_id, .. } => {
                let row = client
                    .query_opt(
                        "SELECT universe_id, user_id AS owner_id FROM antiabuse_findings
                         WHERE id = $1",
                        &[finding_id],
                    )
                    .await?;
                owned("finding", finding_id.to_string(), row)
            }
            Self::DecideAppeal { appeal_id, .. } => {
                let row = client
                    .query_opt(
                        "SELECT universe_id, user_id AS owner_id FROM ban_appeals WHERE id = $1",
                        &[appeal_id],
                    )
                    .await?;
                owned("appeal", appeal_id.to_string(), row)
            }
            Self::Promotion(change) => change.target(&**client).await,
            Self::Reward(change) => change.target().ok_or(StaffError::NotFound),
            // The caller asks for the target of what was asked for.
            Self::DecideGrant { grant_id, .. } => Ok(StaffTarget::platform("grant", grant_id)),
            Self::Ads(change) => Ok(change.target()),
            Self::Shards(change) => Ok(change.target()),
            Self::CreateBots { universe_id, .. } => Ok(StaffTarget::in_universe(
                *universe_id,
                "universe",
                universe_id,
                None,
            )),
            Self::ConfigureBot { user_id, .. } => BotScope::One(*user_id).target(&client).await,
            Self::PauseBots { scope, .. } | Self::RemoveBots { scope } => {
                scope.target(&client).await
            }
        }
    }

    async fn apply(&self, work: &Work<'_>) -> Result<Done, StaffError> {
        match self {
            Self::Ban {
                user_id,
                ends_at_unix,
                case_id,
            } => bans::ban(work, *user_id, *ends_at_unix, *case_id).await,
            Self::PasswordRecovery {
                user_id,
                address,
                require,
            } => address.recover(work, *user_id, *require).await,
            Self::LeaderboardVisibility {
                user_id,
                universe_id,
                hidden,
            } => players::set_leaderboard_visibility(work, *user_id, *universe_id, *hidden).await,
            Self::AnswerSupport {
                id,
                universe_id,
                status,
                response,
            } => support::answer(work, *id, *universe_id, status, response).await,
            Self::VerifyEmail { user_id, address } => address.apply(work, *user_id).await,
            Self::Unban { user_id } => bans::unban(work, *user_id).await,
            Self::Warn { user_id, case_id } => cases::warn(work, *user_id, *case_id).await,
            Self::Mute {
                user_id,
                channel_id,
                ends_at_unix,
            } => mutes::mute(work, *user_id, *channel_id, *ends_at_unix).await,
            Self::Unmute {
                user_id,
                channel_id,
            } => mutes::unmute(work, *user_id, *channel_id).await,
            Self::SetChatSlowMode {
                universe_id,
                channel_id,
                seconds,
            } => mutes::slow_mode(work, *universe_id, *channel_id, *seconds).await,
            Self::ClearChat {
                universe_id,
                channel_id,
                through_id,
            } => mutes::clear(work, *universe_id, *channel_id, *through_id).await,
            Self::DeleteChatLine { line_id } => mutes::delete_line(work, *line_id).await,
            Self::AdjustResources {
                place,
                metal,
                crystal,
                deuterium,
                ..
            } => holdings::adjust_resources(work, *place, [*metal, *crystal, *deuterium]).await,
            Self::AdjustUnits { place, units, .. } => {
                holdings::adjust_units(work, *place, units).await
            }
            Self::SetResearch {
                user_id,
                technology,
                expected_level,
                level,
            } => holdings::set_research(work, *user_id, technology, *expected_level, *level).await,
            Self::SetPlanet {
                user_id,
                planet_id,
                expected,
                metadata,
            } => planet_metadata::apply(work, *user_id, *planet_id, expected, metadata).await,
            Self::SetBuilding {
                place,
                building,
                level,
                ..
            } => holdings::set_building(work, *place, building, *level).await,
            Self::QueueBuilding {
                user_id,
                place,
                building,
                level,
            } => building_orders::enqueue(work, *user_id, *place, building, *level).await,
            Self::CancelBuilding {
                user_id,
                place,
                order_id,
            } => building_orders::cancel(work, *user_id, *place, *order_id).await,
            Self::ShopGrant {
                user_id,
                code,
                cosmetic,
                planet_id,
                expected_price,
            } => {
                grants::deliver_shop(work, *user_id, code, *cosmetic, *planet_id, *expected_price)
                    .await
            }
            Self::AdjustDarkMatter { user_id, amount } => {
                holdings::adjust_dark_matter(work, *user_id, *amount).await
            }
            Self::MovePlanet {
                planet_id,
                galaxy,
                system,
                position,
            } => fleets::move_planet(work, *planet_id, (*galaxy, *system, *position)).await,
            Self::RecallFleet { fleet_id } => fleets::recall(work, *fleet_id).await,
            Self::RetryFleet { fleet_id } => fleets::retry(work, *fleet_id).await,
            Self::SendFleetHome { fleet_id } => fleets::send_home(work, *fleet_id).await,
            Self::RefundOrder { kind, order_id } => {
                fleets::refund_order(work, *kind, *order_id).await
            }
            Self::AssignCase { case_id, staff_id } => {
                cases::assign(work, *case_id, *staff_id).await
            }
            Self::NoteCase { case_id, note } => cases::note(work, *case_id, note).await,
            Self::DecideCase { case_id, decision } => {
                cases::decide(work, *case_id, *decision).await
            }
            Self::SetUniverseSetting {
                universe_id,
                key,
                value,
            } => {
                settings::scoped(
                    work,
                    *universe_id,
                    None,
                    Some(key),
                    crate::config::SettingChange::Set(value),
                )
                .await
            }
            Self::ResetUniverseSetting { universe_id, key } => {
                settings::scoped(
                    work,
                    *universe_id,
                    None,
                    Some(key),
                    crate::config::SettingChange::Reset,
                )
                .await
            }
            Self::ResetUniverseSettingCategory {
                universe_id,
                category,
            } => {
                settings::scoped(
                    work,
                    *universe_id,
                    Some(category),
                    None,
                    crate::config::SettingChange::Reset,
                )
                .await
            }
            Self::SetSetting { key, value } => settings::set(work, key, value).await,
            Self::ResetSetting { key } => settings::reset(work, key).await,
            Self::ResetSettingCategory { category } => {
                settings::reset_category(work, category).await
            }
            Self::RestoreSetting { change_id } => settings::restore(work, *change_id).await,
            Self::PublishNotice { universe_id, .. } | Self::WithdrawNotice { universe_id, .. } => {
                settings::notices(work, *universe_id, self).await
            }
            Self::CreateUniverse {
                name,
                description,
                play_hours,
                speed,
                registration_open,
                seed,
            } => {
                let input = UniverseCreateInput {
                    name: name.clone(),
                    speed: *speed,
                    registration_open: *registration_open,
                    seed: *seed,
                };
                settings::create_universe(work, &input, description, play_hours).await
            }
            Self::ChangeUniverse {
                universe_id,
                change,
            } => settings::change_universe(work, *universe_id, change).await,
            Self::EndMaintenance { universe_id } => {
                settings::end_maintenance(work, *universe_id).await
            }
            Self::OpenIncident { incident } => settings::open_incident(work, incident).await,
            Self::UpdateIncident {
                incident_id,
                incident,
            } => settings::update_incident(work, *incident_id, incident).await,
            Self::StartView { user_id } => views::start(work, *user_id).await,
            Self::EndView { view_id } => views::end(work, *view_id).await,
            Self::Payment(change) => change.apply(work).await,
            Self::SetAntiabuseRule { rule } => anticheat::set_rule(work, rule, None).await,
            Self::UniverseAntiabuseRule {
                universe_id,
                rule,
                reset_to,
            } => anticheat::set_rule(work, rule, Some((*universe_id, *reset_to))).await,
            Self::ResetAntiabuseRule {
                key,
                expected_version,
            } => anticheat::reset_rule(work, *key, *expected_version).await,
            Self::JudgeFinding {
                finding_id,
                confirmed,
                and_ban,
            } => anticheat::judge_finding(work, *finding_id, *confirmed, *and_ban).await,
            Self::ReleaseRuleBan { case_id } => anticheat::release_ban(work, *case_id).await,
            Self::DecideAppeal { appeal_id, accept } => {
                anticheat::decide_appeal(work, *appeal_id, *accept).await
            }
            Self::Promotion(change) => change.apply(work).await,
            Self::Reward(change) => change.apply(work).await,
            // `try_staff_change` has read what was asked for and calls `grants::decide`.
            Self::DecideGrant { .. } => Err(StaffError::NotFound),
            Self::Shards(change) => change.apply(work).await,
            Self::Ads(change) => change.apply(work).await,
            Self::CreateBots {
                universe_id,
                count,
                settings,
            } => bots::create(work, *universe_id, *count, settings).await,
            Self::ConfigureBot { user_id, change } => bots::configure(work, *user_id, change).await,
            Self::PauseBots { scope, paused } => bots::pause(work, *scope, *paused).await,
            Self::RemoveBots { scope } => bots::remove(work, *scope).await,
        }
    }
}

impl Database {
    /// Carries out one change, or refuses it. Both are in the audit log. The
    /// same request sent again gets the first answer and changes nothing.
    pub async fn staff_change(
        &self,
        actor: &StaffActor,
        request: &StaffRequest,
    ) -> Result<Value, StaffError> {
        if !(8..=64).contains(&request.command_id.len())
            || !request
                .command_id
                .bytes()
                .all(|byte| byte.is_ascii_graphic())
        {
            return Err(StaffError::Invalid("command_id"));
        }
        for _ in 1..ATTEMPTS {
            match self.try_staff_change(actor, request).await {
                Err(StaffError::Busy(_)) => {}
                result => return result,
            }
        }
        self.try_staff_change(actor, request).await
    }

    async fn try_staff_change(
        &self,
        actor: &StaffActor,
        request: &StaffRequest,
    ) -> Result<Value, StaffError> {
        let staff_id = actor.user_id().ok_or(StaffError::SessionRequired)?;
        let change = &request.change;
        let reason = request.reason.as_deref().unwrap_or_default().trim();
        let asked = match change {
            StaffChange::DecideGrant {
                grant_id,
                approve,
                single_shard,
            } => Some((
                *grant_id,
                *approve,
                *single_shard,
                self.asked_grant(*grant_id).await?,
            )),
            _ => None,
        };
        // The second person must be allowed to do what they approve.
        let about = asked
            .as_ref()
            .map_or(change, |(_, _, _, asked)| &asked.change);
        let mut target = about.target(self).await?;
        if about.worth() == Worth::Player {
            let requester = asked
                .as_ref()
                .map_or(staff_id, |(_, _, _, grant)| grant.requested_by);
            let self_grant = target.player_id() == Some(requester) && about.is_player_edit();
            target = target.giving(self_grant);
        }
        let permission = match change.setting() {
            Some(setting) => self.setting_permission(setting).await?,
            None => change.permission(),
        };
        let mut client = self.pool.get().await?;
        let mut action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: change.name(),
                permission,
                destructive: change.is_destructive()
                    || (change.setting().is_some() && permission == Permission::AdminManage)
                    || (target.player_id() == Some(staff_id) && about.is_player_edit()),
                target: target.clone(),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        if change.needs_reason() && reason.is_empty() {
            return Err(action.refuse(StaffError::Invalid("reason_required")).await);
        }
        if let (Some(setting), true) = (change.setting(), actor.is_mcp()) {
            if self.setting_limits_assistants(setting).await? {
                return Err(action.refuse(StaffError::PermissionDenied).await);
            }
        }
        let done = async {
            let transaction = action.transaction();
            // Never wait for long: somebody is looking at a form.
            transaction
                .batch_execute("SET LOCAL lock_timeout = '5s'")
                .await?;
            if let Some(answer) = claim_command(transaction, staff_id, request, reason).await? {
                if actor.approval().is_some() || actor.is_rehearsal() {
                    // Done before in another way, so there is nothing to approve.
                    return Err(StaffError::Conflict("command_id_reused"));
                }
                return Ok(Err(answer));
            }
            let work = Work {
                transaction,
                actor,
                staff_id,
                approved_by: None,
                reason,
            };
            let done = match &asked {
                Some((grant_id, approve, single_shard, asked)) => {
                    grants::decide(&work, *grant_id, asked, *approve, *single_shard).await?
                }
                None => match grants::admit(&work, change, &target).await? {
                    Some(waiting) => waiting,
                    None => change.apply(&work).await?,
                },
            };
            transaction
                .execute(
                    "UPDATE staff_commands SET answer = $3
                     WHERE actor_user_id = $1 AND command_id = $2",
                    &[&staff_id, &request.command_id, &Json(&done.answer)],
                )
                .await?;
            Ok(Ok(done))
        }
        .await;
        match done {
            // Dropping the action undoes it. The answer is what it did.
            Ok(Ok(done)) if actor.is_rehearsal() => {
                let mut seen = action.described();
                let player = seen["target"]["playerId"]
                    .as_i64()
                    .and_then(|id| i32::try_from(id).ok());
                let name = action
                    .transaction()
                    .query_opt("SELECT username::TEXT FROM users WHERE id = $1", &[&player])
                    .await?;
                seen["target"]["playerName"] = json!(name.map(|row| row.get::<_, String>(0)));
                seen["reason"] = json!(reason);
                seen["before"] = without_secrets(done.before);
                seen["after"] = without_secrets(done.after);
                Ok(seen)
            }
            Ok(Ok(done)) => {
                // Known only now for something that was just created.
                for created in [
                    "incidentId",
                    "createdUniverseId",
                    "saleId",
                    "adNetworkId",
                    "adImageId",
                    "adCampaignId",
                    "seasonId",
                ] {
                    if let Some(id) = done.answer.get(created) {
                        action.set_target_id(id);
                    }
                }
                if done.answer["waiting"] == true {
                    action.set_name("grant.request");
                }
                action.set_answer(done.answer.clone());
                action.finish(Some(done.before), Some(done.after)).await?;
                Ok(done.answer)
            }
            // Dropping the action undoes what it began.
            Ok(Err(answer)) => Ok(answer),
            Err(error @ (StaffError::Busy(_) | StaffError::Database(_))) => Err(error),
            Err(refusal) => Err(action.refuse(refusal).await),
        }
    }

    /// Forgets the numbers of requests that nobody will send again.
    pub async fn delete_old_staff_commands(&self) -> Result<u64, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .execute(
                "DELETE FROM staff_commands WHERE created_at < now() - INTERVAL '30 days'",
                &[],
            )
            .await?)
    }
}

/// `None` if this request is new. A second one waits here for the first.
async fn claim_command(
    transaction: &Transaction<'_>,
    staff_id: i32,
    request: &StaffRequest,
    reason: &str,
) -> Result<Option<Value>, StaffError> {
    let fingerprint = Sha256::digest(format!("{:?}\n{reason}", request.change)).to_vec();
    let claimed = transaction
        .execute(
            "INSERT INTO staff_commands (actor_user_id, command_id, action, fingerprint)
             VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            &[
                &staff_id,
                &request.command_id,
                &request.change.name(),
                &fingerprint,
            ],
        )
        .await?;
    if claimed == 1 {
        return Ok(None);
    }
    let first = transaction
        .query_one(
            "SELECT fingerprint, answer FROM staff_commands
             WHERE actor_user_id = $1 AND command_id = $2",
            &[&staff_id, &request.command_id],
        )
        .await?;
    if first.get::<_, Vec<u8>>("fingerprint") != fingerprint {
        return Err(StaffError::Conflict("command_id_reused"));
    }
    Ok(Some(
        first
            .get::<_, Option<Value>>("answer")
            .unwrap_or(Value::Null),
    ))
}

/// Tells a player what staff did, in the transaction that does it. The browser
/// translates by `event` and `facts`; the texts are for everything else. The
/// name of the staff member is never in it.
async fn tell_player(
    transaction: &Transaction<'_>,
    user_id: i32,
    event: &str,
    facts: Value,
) -> Result<(), StaffError> {
    notify(
        transaction,
        &NotificationInput {
            metadata: Some(json!({"event": event, "facts": facts})),
            ..NotificationInput::of(user_id, "staff_action")
        },
    )
    .await
    .map(|_| ())
    .map_err(|error| match error {
        NotifyError::Database(error) => error.into(),
        other => StaffError::Database(other.to_string()),
    })
}

impl From<GameplayWriteError> for StaffError {
    fn from(error: GameplayWriteError) -> Self {
        match error {
            GameplayWriteError::NotFound => Self::NotFound,
            GameplayWriteError::Retryable(cause) => Self::Busy(cause),
            GameplayWriteError::Conflict(_)
            | GameplayWriteError::QueueBusy
            | GameplayWriteError::StaleState
            | GameplayWriteError::UniverseFull
            | GameplayWriteError::InsufficientResources => Self::Conflict("state_changed"),
            GameplayWriteError::Invalid(_) => Self::Invalid("input"),
            GameplayWriteError::Database(cause) => Self::Database(cause),
        }
    }
}

impl From<FleetWriteError> for StaffError {
    fn from(error: FleetWriteError) -> Self {
        match error {
            FleetWriteError::NotFound => Self::NotFound,
            FleetWriteError::Retryable(cause) => Self::Busy(cause),
            FleetWriteError::Database(cause) => Self::Database(cause),
            _ => Self::Conflict("fleet_state"),
        }
    }
}
