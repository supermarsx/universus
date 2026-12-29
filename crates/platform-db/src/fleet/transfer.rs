//! Direct, cross-player transports only. Launch and arrival hold both users
//! in id order. Outbound ships reserve headroom but never grant credit.
//! Only a completed delivery consumes a return or creates a new obligation.
use super::types::{map_fleet_db_error, FleetWriteError};
use crate::cached::{Cached, Transaction};
use serde_json::Value;

struct Credit {
    fleet: i32,
    loan: i64,
    gift: i64,
    loan_paid: i64,
    gift_paid: i64,
}

/// Settle oldest loans before consuming temporary gift credit. A returned
/// unit cannot be reused, even if a third shipment arrives in the same tick.
fn settle(credits: &mut [Credit], mut amount: i64) -> i64 {
    for entry in &mut *credits {
        entry.loan_paid = amount.min(entry.loan);
        amount -= entry.loan_paid;
    }
    for entry in credits {
        entry.gift_paid = amount.min(entry.gift);
        amount -= entry.gift_paid;
    }
    amount
}

pub(super) async fn check(
    tx: &Transaction<'_>,
    world: i64,
    sender: i32,
    recipient: i32,
    [metal, crystal, deuterium]: [i64; 3],
    delivery: Option<i32>,
) -> Result<Option<&'static str>, FleetWriteError> {
    if sender == recipient || [metal, crystal, deuterium] == [0, 0, 0] {
        return Ok(None);
    }
    let policy=tx.query_one(
        "SELECT jsonb_object_agg(replace(p.parameter_key,'fair_play.transfer_',''),
                  COALESCE(w.game_settings->>p.parameter_key,p.current_value)),
                EXTRACT(epoch FROM statement_timestamp())::float8,
                EXTRACT(epoch FROM COALESCE(w.launch_at,w.created_at))::float8
         FROM universes w CROSS JOIN config_parameters p
         WHERE w.id=$1 AND starts_with(p.parameter_key,'fair_play.transfer_') AND p.retired_at IS NULL
         GROUP BY w.id", &[&world]).await.map_err(map_fleet_db_error)?;
    let settings: Value = policy.get(0);
    if settings["enabled"] != "true" {
        return Ok(None);
    }
    let number = |key: &str| {
        settings[key]
            .as_str()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|value| (0..=1_000_000_000).contains(value))
            .ok_or_else(|| FleetWriteError::Database(format!("invalid transfer setting {key}")))
    };
    let observe = settings["observe_only"] == "true";
    let alliance_exempt = settings["alliance_exempt"] == "true";
    let at: f64 = policy.get(1);
    let opening: f64 = policy.get(2);
    // Compare the same ordering as the player board, including its tie-break.
    // Opting out of public rankings must not bypass a transfer rule.
    let pair=tx.query_one(
        "SELECT (COALESCE(a.total_score,0),-EXTRACT(epoch FROM COALESCE(a.total_reached_at,'infinity')),-s.id)
              < (COALESCE(b.total_score,0),-EXTRACT(epoch FROM COALESCE(b.total_reached_at,'infinity')),-r.id),
             fair_play_exempt(s.id,$1,'transfer') OR fair_play_exempt(r.id,$1,'transfer')
             OR ($4 AND EXISTS(SELECT 1 FROM alliance_members x JOIN alliance_members y USING(alliance_id)
                         WHERE x.user_id=s.id AND y.user_id=r.id))
         FROM users s JOIN users r ON s.universe_id=r.universe_id
         LEFT JOIN player_scores a ON a.user_id=s.id
         LEFT JOIN player_scores b ON b.user_id=r.id
         WHERE s.universe_id=$1 AND s.id=$2 AND r.id=$3",
         &[&world,&sender,&recipient,&alliance_exempt]).await.map_err(map_fleet_db_error)?;
    let push: bool = pair.get(0);
    let exempt: bool = pair.get(1);
    let crystal_rate = number("crystal_percent")?;
    let deut_rate = number("deuterium_percent")?;
    // Even very large observed shipments must fit the receipt. The largest
    // configurable cap is far below the saturation point.
    let amount = metal
        .saturating_mul(100)
        .saturating_add(crystal.saturating_mul(crystal_rate))
        .saturating_add(deuterium.saturating_mul(deut_rate));
    let mut credits = tx
        .query(
            "SELECT fleet_id,loan_cents,CASE WHEN return_by>to_timestamp($4::float8)
             THEN outstanding_cents-loan_cents ELSE 0 END
         FROM fair_play_transfers WHERE universe_id=$1 AND user_id=$3 AND recipient_id=$2
           AND outstanding_cents>0 AND (return_by>to_timestamp($4::float8) OR loan_cents>0)
         ORDER BY delivered_at,fleet_id",
            &[&world, &sender, &recipient, &at],
        )
        .await
        .map_err(map_fleet_db_error)?
        .iter()
        .map(|row| Credit {
            fleet: row.get(0),
            loan: row.get(1),
            gift: row.get(2),
            loan_paid: 0,
            gift_paid: 0,
        })
        .collect::<Vec<_>>();
    let mut reserved = 0_i64;
    let mut reserved_week = 0_i64;
    if delivery.is_none() {
        // Reserve only net new value. Never treat a promised incoming
        // shipment as repayment: it can still be recalled.
        let rows=tx.query(
                "SELECT f.target_owner_id,
                    LEAST(GREATEST(0,SUM(f.cargo_metal::numeric*100+f.cargo_crystal::numeric*$4::bigint+
                      f.cargo_deuterium::numeric*$5::bigint)-CASE WHEN f.target_owner_id=$7 THEN 0 ELSE COALESCE((SELECT SUM(CASE WHEN t.return_by>to_timestamp($3::float8)
                      THEN t.outstanding_cents ELSE t.loan_cents END) FROM fair_play_transfers t
                      WHERE t.universe_id=$1 AND t.recipient_id=$2 AND t.user_id=f.target_owner_id AND t.outstanding_cents>0),0) END),
                      9223372036854775807)::bigint
                 FROM fleets f WHERE f.user_id=$2 AND f.universe_id=$1 AND f.mission_type='transport'
                   AND f.status='outbound' AND f.target_owner_id<>$2
                   AND NOT fair_play_exempt(f.target_owner_id,$1,'transfer')
                   AND NOT ($6 AND EXISTS(SELECT 1 FROM alliance_members x JOIN alliance_members y USING(alliance_id)
                         WHERE x.user_id=$2 AND y.user_id=f.target_owner_id))
                 GROUP BY f.target_owner_id",
                 &[&world,&sender,&at,&crystal_rate,&deut_rate,&alliance_exempt,&recipient]).await.map_err(map_fleet_db_error)?;
        for row in rows {
            let value: i64 = row.get(1);
            if row.get::<_, i32>(0) == recipient {
                reserved = value;
            } else {
                reserved_week = reserved_week.saturating_add(value);
            }
        }
    }
    let outstanding = settle(&mut credits, amount.saturating_add(reserved));
    let mut loan = 0;
    let mut violation = None;
    if outstanding > 0 && !exempt {
        let weekly = number("weekly_limit")? * 100;
        let limit = number(if push { "push_limit" } else { "pull_limit" })? * 100;
        let loan_limit = number("loan_limit")? * 100;
        let history=tx.query_one(
            "SELECT
             LEAST(COALESCE(sum(outstanding_cents-loan_cents) FILTER (WHERE recipient_id=$3 AND return_by>to_timestamp($4::float8)),0),9223372036854775807)::bigint,
             LEAST(COALESCE(sum(loan_cents) FILTER (WHERE recipient_id=$3),0),9223372036854775807)::bigint,
             LEAST(COALESCE(sum(outstanding_cents) FILTER (WHERE delivered_at>to_timestamp($4::float8)-INTERVAL '168 hours'),0),9223372036854775807)::bigint,
             EXISTS(SELECT 1 FROM fair_play_transfers t WHERE t.universe_id=$1 AND t.outstanding_cents>0
                    AND (t.user_id IN ($2,$3) OR t.recipient_id IN ($2,$3))
                    AND t.loan_cents>0 AND t.return_by<=to_timestamp($4::float8))
             FROM fair_play_transfers WHERE universe_id=$1 AND user_id=$2 AND outstanding_cents>0
               AND (recipient_id=$3 OR delivered_at>to_timestamp($4::float8)-INTERVAL '168 hours')",
            &[&world,&sender,&recipient,&at]).await.map_err(map_fleet_db_error)?;
        let gifts: i64 = history.get(0);
        let loans: i64 = history.get(1);
        let sent: i64 = history.get(2);
        let overdue: bool = history.get(3);
        let required = outstanding.saturating_sub((limit - gifts).max(0)).max(0);
        // Observe-only findings cannot silently create a debt that later
        // blocks handover reviews or turns overdue when enforcement begins.
        if !observe {
            loan = required.min(outstanding);
        }
        violation = if number("embargo_hours")? > 0
            && at < opening + number("embargo_hours")? as f64 * 3600.0
        {
            Some("transfer_embargo")
        } else if overdue {
            Some("transfer_overdue")
        } else if weekly > 0
            && sent
                .saturating_add(outstanding)
                .saturating_add(reserved_week)
                > weekly
        {
            Some("transfer_weekly")
        } else if required.saturating_add(loans) > loan_limit {
            Some(if push {
                "transfer_push"
            } else {
                "transfer_pull"
            })
        } else {
            None
        };
        if !observe && violation.is_some() {
            return Ok(violation);
        }
    }
    if let Some(fleet) = delivery {
        for entry in credits {
            let paid = entry.gift_paid + entry.loan_paid;
            if paid == 0 {
                continue;
            }
            if tx.execute("UPDATE fair_play_transfers SET outstanding_cents=outstanding_cents-$2,
                 loan_cents=loan_cents-$3 WHERE fleet_id=$1 AND outstanding_cents>=$2 AND loan_cents>=$3",
                 &[&entry.fleet,&paid,&entry.loan_paid]).await.map_err(map_fleet_db_error)?!=1 {
                return Err(FleetWriteError::Retryable("transfer changed".into()));
            }
        }
        if !exempt {
            let direction = if push { "push" } else { "pull" };
            let hours = number("return_hours")? as i32;
            tx.execute("INSERT INTO fair_play_transfers
                (fleet_id,universe_id,user_id,recipient_id,delivered_at,return_by,direction,value_cents,outstanding_cents,loan_cents,observed)
                VALUES($1,$2,$3,$4,to_timestamp($5::float8),to_timestamp($5::float8)+make_interval(hours=>$6),$7,$8,$9,$10,$11)",
                &[&fleet,&world,&sender,&recipient,&at,&hours,&direction,&amount,&outstanding,&loan,&violation]).await.map_err(map_fleet_db_error)?;
        }
    }
    Ok(None)
}
