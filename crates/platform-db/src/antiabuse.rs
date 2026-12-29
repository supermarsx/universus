//! Anti-cheat (ANT-001 to ANT-020).
//!
//! [`Database::antiabuse_slice`] is the whole of it: it notes from which
//! networks accounts are used, looks at stored play with the rules of
//! `game_antiabuse`, writes down what they find, opens cases for staff, and asks
//! [`Database::ban_for_rule`] for a ban where a rule says so. It works in short
//! transactions and can stop after any of them:
//!
//! * findings, their cases and the place of the scan are one transaction, and
//!   what a finding covers counts in no other one;
//! * only findings made since the player's last ban count towards the next, so
//!   neither a restart nor the end of a ban brings the old evidence back.
//!
//! Nothing here is ever told to a player except through the ban itself.

mod appeals;
mod detours;
mod enforcement;
mod opinions;
mod requests;
mod review;
mod rules;
mod scan;
mod slices;

pub use appeals::*;
pub(crate) use enforcement::{ban_outlook, BanOutlook};
pub use opinions::*;
pub use requests::*;
pub use review::*;
pub(crate) use rules::{current_rules, store_rule};

use crate::{Database, StaffError};

/// What one pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AntiabusePass {
    /// Another worker was at it, so this one did nothing.
    pub skipped: bool,
    pub findings: u64,
    /// Findings and bans that a rule only wrote down.
    pub trials: u64,
    pub bans: u64,
    /// Accounts or alliances with so much play that looking took too long.
    pub left_out: u64,
    /// Players whose ban could not be carried out. The next pass tries again.
    pub failed: u64,
}

/// What a short piece of work did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AntiabuseSlice {
    pub pass: AntiabusePass,
    pub passes_done: u64,
}

impl Database {
    /// Deletes what has been kept long enough: networks and browsers when the
    /// rule does not look at them any more, everything after 180 days. A finding
    /// stays while the case about it is open.
    pub async fn forget_old_antiabuse_data(&self) -> Result<u64, StaffError> {
        let rules = self.current_antiabuse_rules().await?;
        let retention = |set: &rules::RuleSet| {
            (set.get(game_antiabuse::RuleKey::SharedAccess).window_hours + 23) / 24
        };
        let days = retention(&rules.global);
        let worlds: Vec<i64> = rules.scoped.keys().copied().collect();
        let scoped: Vec<i32> = rules.scoped.values().map(retention).collect();
        let client = self.pool.get().await?;
        let mut deleted = client
            .execute(
                "DELETE FROM antiabuse_access
                 WHERE day < (now() AT TIME ZONE 'UTC')::DATE - LEAST(COALESCE(
                  ($3::INTEGER[])[array_position($2::BIGINT[],universe_id)],$1::INTEGER),179)",
                &[&days, &worlds, &scoped],
            )
            .await?;
        for sql in [
            "DELETE FROM antiabuse_findings WHERE found_at < now() - INTERVAL '180 days'
                AND NOT EXISTS (SELECT 1 FROM moderation_cases
                                WHERE id = case_id AND status = 'open')",
            "DELETE FROM antiabuse_opinions WHERE requested_at < now() - INTERVAL '180 days'",
            "DELETE FROM antiabuse_passages WHERE at < now() - INTERVAL '180 days'",
            "DELETE FROM antiabuse_request_days
             WHERE day < (now() AT TIME ZONE 'UTC')::DATE - 180",
        ] {
            deleted += client.execute(sql, &[]).await?;
        }
        Ok(deleted)
    }
}
