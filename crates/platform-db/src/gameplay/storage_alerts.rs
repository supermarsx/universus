//! Storage notices use the production forecast without settling, spending or
//! changing the planet clock. Its alert state and notices commit together.
use super::settle::planet_accrual;
use crate::{notify, Database, DbResult, NotificationInput};
use serde_json::json;

fn storage_band(amount: i64, capacity: i64, old: i16) -> i16 {
    // Hysteresis prevents a stream of notices when small orders briefly
    // dip below a threshold. A delivery straight to full sends one notice.
    if capacity <= 0 {
        return 0;
    }
    let stock = i128::from(amount) * 100;
    let cap = i128::from(capacity);
    if amount >= capacity || (old == 2 && stock >= 95 * cap) {
        2
    } else if stock >= 90 * cap || (old > 0 && stock >= 85 * cap) {
        1
    } else {
        0
    }
}

impl Database {
    pub async fn check_storage_alerts(&self, limit: usize) -> DbResult<usize> {
        let mut client = self.pool.get().await.map_err(|e| e.to_string())?;
        let mut checked = 0;
        for _ in 0..limit.min(256) {
            let tx = client.transaction().await.map_err(|e| e.to_string())?;
            let next = tx
                .query_opt(
                    "SELECT p.id,p.user_id,p.name,p.storage_bands,
                        u.vacation_mode OR u.is_banned OR u.privacy_erasure_pending
                        OR EXISTS(SELECT FROM bots b WHERE b.user_id=p.user_id) AS skip
                 FROM planets p JOIN users u ON u.id=p.user_id
                 WHERE p.user_id IS NOT NULL AND p.storage_due<=statement_timestamp()
                 ORDER BY p.storage_due,p.id LIMIT 1 FOR UPDATE OF p SKIP LOCKED",
                    &[],
                )
                .await
                .map_err(|e| e.to_string())?;
            let Some(row) = next else {
                break;
            };
            let id: i32 = row.get("id");
            let owner: i32 = row.get("user_id");
            let mut bands: i16 = row.get("storage_bands");
            let mut delay = 3600_i32;
            if !row.get::<_, Option<bool>>("skip").unwrap_or(true) {
                let (_, stock, _, _) = planet_accrual(&tx, owner, id, None, false)
                    .await
                    .map_err(super::settle::read_materialization_error)?;
                for (i, (resource, amount, capacity, rate)) in [
                    (
                        "metal",
                        stock.metal.units,
                        stock.metal_storage,
                        stock.metal_per_hour,
                    ),
                    (
                        "crystal",
                        stock.crystal.units,
                        stock.crystal_storage,
                        stock.crystal_per_hour,
                    ),
                    (
                        "deuterium",
                        stock.deuterium.units,
                        stock.deuterium_storage,
                        stock.deuterium_per_hour,
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let shift = i * 2;
                    let old = (bands >> shift) & 3;
                    let band = storage_band(amount, capacity, old);
                    bands = (bands & !(3 << shift)) | (band << shift);
                    if band > old {
                        let event = if band == 2 {
                            "storage_full"
                        } else {
                            "storage_near_full"
                        };
                        notify(&tx,&NotificationInput{
                            reference:Some(("planet",id)),
                            metadata:Some(json!({"event":event,"planetId":id,"planetName":row.get::<_,String>("name"),
                                "resource":resource,"amount":amount,"capacity":capacity,
                                "percent":(100_i128*i128::from(amount)/i128::from(capacity)).min(100) as i32})),
                            ..NotificationInput::of(owner,event)
                        }).await.map_err(|e|e.to_string())?;
                    }
                    if band < 2 && rate > 0.0 {
                        let threshold = capacity as f64 * if band == 0 { 0.9 } else { 1.0 };
                        delay = delay.min(
                            (((threshold - amount as f64) * 3600.0 / rate).ceil() as i32).max(15),
                        );
                    }
                }
            }
            tx.execute("UPDATE planets SET storage_bands=$2,storage_due=statement_timestamp()+$3::int*interval '1 second' WHERE id=$1",
                &[&id,&bands,&delay]).await.map_err(|e|e.to_string())?;
            tx.commit().await.map_err(|e| e.to_string())?;
            checked += 1;
        }
        Ok(checked)
    }
}

#[test]
fn storage_thresholds_rearm_after_meaningful_spending() {
    let mut band = 0;
    for (stock, expected) in [
        (89, 0),
        (90, 1),
        (89, 1),
        (100, 2),
        (96, 2),
        (94, 1),
        (84, 0),
        (120, 2),
    ] {
        band = storage_band(stock, 100, band);
        assert_eq!(band, expected);
    }
}
