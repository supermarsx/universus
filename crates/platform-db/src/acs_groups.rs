//! Joint combat (ACS) groups and their members.

use crate::{Database, DbResult};

#[derive(Clone)]
pub struct AcsGroupRow {
    pub id: i64,
    pub mission_type: String,
    pub target_galaxy: i32,
    pub target_system: i32,
    pub target_position: i32,
    pub member_count: i32,
    pub departure_window_start: String,
    pub departure_window_end: String,
    pub notes: Option<String>,
}

const ACS_GROUP_SELECT: &str = "SELECT
        acs.id::BIGINT AS id,
        acs.mission_type,
        acs.target_galaxy,
        acs.target_system,
        acs.target_position,
        TO_CHAR(acs.departure_window_start::TIMESTAMPTZ AT TIME ZONE 'UTC',
                'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS departure_window_start,
        TO_CHAR(acs.departure_window_end::TIMESTAMPTZ AT TIME ZONE 'UTC',
                'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS departure_window_end,
        acs.notes,
        (SELECT COUNT(*) FROM acs_group_members AS member
         WHERE member.group_id = acs.id)::INTEGER AS member_count
 FROM acs_groups AS acs";

impl Database {
    pub async fn list_acs_groups(&self) -> DbResult<Vec<AcsGroupRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(&format!("{ACS_GROUP_SELECT} ORDER BY acs.id"), &[])
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.iter().map(map_acs_group_row).collect())
    }

    pub async fn get_acs_group(&self, id: i64) -> DbResult<Option<AcsGroupRow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_opt(
                &format!("{ACS_GROUP_SELECT} WHERE acs.id = $1::BIGINT"),
                &[&id],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(row.as_ref().map(map_acs_group_row))
    }
}

fn map_acs_group_row(row: &tokio_postgres::Row) -> AcsGroupRow {
    AcsGroupRow {
        id: row.get::<_, i64>("id"),
        mission_type: row.get::<_, String>("mission_type"),
        target_galaxy: row.get::<_, i32>("target_galaxy"),
        target_system: row.get::<_, i32>("target_system"),
        target_position: row.get::<_, i32>("target_position"),
        member_count: row.get::<_, i32>("member_count"),
        departure_window_start: row.get::<_, String>("departure_window_start"),
        departure_window_end: row.get::<_, String>("departure_window_end"),
        notes: row.get::<_, Option<String>>("notes"),
    }
}
