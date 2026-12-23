//! `restore-server.sh` leaves a row in every database it restores. As long as it
//! is not released, `service-role.sh` lets no service in.

use std::time::SystemTime;

use serde_json::Value;

use super::{text, ErasedAccount};
use crate::{Database, DbResult};

#[derive(Debug, Clone, Copy)]
pub struct WaitingRestore {
    pub id: i64,
    pub restored_to: SystemTime,
    pub lost_until: SystemTime,
    /// The counters are where nobody has been.
    pub has_numbers: bool,
    pub is_settled: bool,
    pub is_checked: bool,
}

impl Database {
    /// The restore of this database that nobody released yet.
    pub async fn waiting_restore(&self) -> DbResult<Option<WaitingRestore>> {
        let client = self.recovery_client().await?;
        let known: bool = client
            .query_one(
                "SELECT to_regclass('universus_recovery.restore') IS NOT NULL",
                &[],
            )
            .await
            .map_err(text)?
            .get(0);
        if !known {
            return Ok(None);
        }
        Ok(client
            .query_opt(
                "SELECT id, restored_to, lost_until, numbers_at IS NOT NULL AS numbered,
                        settled_at IS NOT NULL AS settled,
                        checked_at IS NOT NULL AS checked
                 FROM universus_recovery.restore WHERE released_at IS NULL
                 ORDER BY id DESC LIMIT 1",
                &[],
            )
            .await
            .map_err(text)?
            .map(|row| WaitingRestore {
                id: row.get("id"),
                restored_to: row.get("restored_to"),
                lost_until: row.get("lost_until"),
                has_numbers: row.get("numbered"),
                is_settled: row.get("settled"),
                is_checked: row.get("checked"),
            }))
    }

    /// How far a copy for looking things up reaches. `restore-server.sh --lost` notes
    /// it there.
    pub async fn lost_state_reaches(&self) -> DbResult<Option<SystemTime>> {
        let client = self.recovery_client().await?;
        let noted: bool = client
            .query_one(
                "SELECT to_regclass('universus_recovery.reached') IS NOT NULL",
                &[],
            )
            .await
            .map_err(text)?
            .get(0);
        if !noted {
            return Ok(None);
        }
        client
            .query_one("SELECT MAX(at) FROM universus_recovery.reached", &[])
            .await
            .map(|row| row.get(0))
            .map_err(text)
    }

    pub async fn note_restore_numbers(&self, id: i64) -> DbResult<()> {
        self.note_restore(
            "UPDATE universus_recovery.restore SET numbers_at = now()
             WHERE id = $1 AND released_at IS NULL",
            &[&id],
        )
        .await
    }

    /// `report` goes without names: the row stays for good.
    pub async fn note_restore_settled(&self, id: i64, report: &Value) -> DbResult<()> {
        self.note_restore(
            "UPDATE universus_recovery.restore SET settled_at = now(), report = $2::TEXT::JSONB
             WHERE id = $1 AND released_at IS NULL",
            &[&id, &report.to_string()],
        )
        .await
    }

    pub async fn note_restore_checked(&self, id: i64) -> DbResult<()> {
        self.note_restore(
            "UPDATE universus_recovery.restore SET checked_at = now()
             WHERE id = $1 AND released_at IS NULL",
            &[&id],
        )
        .await
    }

    /// The accounts on the list that was kept with the backups.
    pub async fn erased_before_the_restore(&self) -> DbResult<Vec<ErasedAccount>> {
        Ok(self
            .recovery_client()
            .await?
            .query(
                "SELECT universe_id, user_id, request_id, to_timestamp(erased_at) AS erased_at
                 FROM universus_recovery.erased",
                &[],
            )
            .await
            .map_err(text)?
            .iter()
            .map(|row| ErasedAccount {
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                request_id: row.get("request_id"),
                erased_at: row.get("erased_at"),
            })
            .collect())
    }

    pub async fn release_restore(&self, id: i64) -> DbResult<()> {
        self.note_restore(
            "UPDATE universus_recovery.restore SET released_at = now()
             WHERE id = $1 AND released_at IS NULL AND settled_at IS NOT NULL
               AND numbers_at IS NOT NULL
               AND checked_at IS NOT NULL",
            &[&id],
        )
        .await?;
        // It has served its purpose, and it is about persons.
        self.recovery_client()
            .await?
            .execute("DELETE FROM universus_recovery.erased", &[])
            .await
            .map(|_| ())
            .map_err(text)
    }

    async fn note_restore(
        &self,
        sql: &str,
        values: &[&(dyn tokio_postgres::types::ToSql + Sync)],
    ) -> DbResult<()> {
        match self
            .recovery_client()
            .await?
            .execute(sql, values)
            .await
            .map_err(text)?
        {
            1 => Ok(()),
            _ => Err("this restore is not waiting for that step".to_string()),
        }
    }
}
