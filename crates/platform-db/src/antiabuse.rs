//! Anti-cheat (ANT-001 to ANT-020).
//!
//! [`Database::antiabuse_pass`] is the whole of it: it notes from which networks
//! accounts are used, looks at stored play with the rules of `game_antiabuse`,
//! writes down what they find, opens cases for staff, and asks
//! [`Database::ban_for_rule`] for a ban where a rule says so. A pass can stop at
//! any point and the next one goes on:
//!
//! * findings, their cases and the time they cover are one transaction, and what
//!   a finding covers counts in no other one;
//! * only findings made since the player's last ban count towards the next, so
//!   neither a restart nor the end of a ban brings the old evidence back.
//!
//! Nothing here is ever told to a player except through the ban itself.

mod appeals;
mod enforcement;
mod opinions;
mod review;
mod rules;
mod scan;

pub use appeals::*;
pub use opinions::*;
pub use review::*;
pub(crate) use rules::store_rule;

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
}

impl Database {
    pub async fn antiabuse_pass(&self) -> Result<AntiabusePass, StaffError> {
        let mut pass = AntiabusePass::default();
        let rules = self.current_antiabuse_rules().await?;
        self.scan_play(&rules, &mut pass).await?;
        if !pass.skipped {
            self.enforce_rules(&rules, &mut pass).await?;
        }
        Ok(pass)
    }

    /// Deletes what has been kept long enough: networks and browsers when the
    /// rule does not look at them any more, everything after 180 days. A finding
    /// stays while the case about it is open.
    pub async fn forget_old_antiabuse_data(&self) -> Result<u64, StaffError> {
        let rules = self.current_antiabuse_rules().await?;
        let days = (rules
            .get(game_antiabuse::RuleKey::SharedAccess)
            .window_hours
            + 23)
            / 24;
        let client = self.pool.get().await?;
        let mut deleted = client
            .execute(
                "DELETE FROM antiabuse_access
                 WHERE day < (now() AT TIME ZONE 'UTC')::DATE - LEAST($1::INTEGER, 179)",
                &[&days],
            )
            .await?;
        for sql in [
            "DELETE FROM antiabuse_findings WHERE found_at < now() - INTERVAL '180 days'
                AND NOT EXISTS (SELECT 1 FROM moderation_cases
                                WHERE id = case_id AND status = 'open')",
            "DELETE FROM antiabuse_opinions WHERE requested_at < now() - INTERVAL '180 days'",
        ] {
            deleted += client.execute(sql, &[]).await?;
        }
        Ok(deleted)
    }
}
