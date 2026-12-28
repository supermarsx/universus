//! Intelligence stays with the original report. Only sharing and orders are mutable here.
use super::{lock_actor, AllianceError, AllianceResult, AllianceRight};
use crate::Database;
use serde_json::{json, Value};

impl Database {
    /// No orders, proposals, report details or player names go on the public profile.
    pub async fn public_alliance_relations(
        &self,
        alliance_id: i32,
        universe: i64,
    ) -> AllianceResult<Option<Value>> {
        let client = self.pool.get().await?;
        let row = client.query_opt(
            "SELECT COALESCE(jsonb_agg(jsonb_build_object('allianceId',other.id,'tag',other.tag,
                      'name',other.name,'kind',relation.kind) ORDER BY other.tag) FILTER (WHERE other.id IS NOT NULL),'[]'::jsonb)
             FROM alliances own
             LEFT JOIN LATERAL (
                SELECT 'pact' AS kind, CASE WHEN d.alliance_id=own.id THEN d.target_alliance_id ELSE d.alliance_id END AS other_id
                FROM diplomatic_relations d
                WHERE own.id IN (d.alliance_id,d.target_alliance_id) AND d.status='alliance' AND d.terminated_at IS NULL
                UNION ALL
                SELECT 'war', CASE WHEN w.attacker_alliance_id=own.id THEN w.defender_alliance_id ELSE w.attacker_alliance_id END
                FROM alliance_wars w WHERE own.id IN (w.attacker_alliance_id,w.defender_alliance_id)
                  AND w.status <> 'ended' AND w.ends_at > now()
             ) relation ON TRUE
             LEFT JOIN alliances other ON other.id=relation.other_id AND other.disbanded_at IS NULL AND other.universe_id=own.universe_id
             WHERE own.id=$1 AND own.universe_id=$2 AND own.disbanded_at IS NULL AND own.publish_relations
             GROUP BY own.id", &[&alliance_id,&universe]
        ).await?;
        Ok(row.map(|r| r.get(0)))
    }

    pub async fn alliance_operations(&self, user: i32) -> AllianceResult<Value> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let actor = lock_actor(&tx, user, None).await?;
        let alliance = actor.alliance_id;
        let fronts:Vec<Value> = tx.query(
            "SELECT w.id, CASE WHEN w.attacker_alliance_id=$1 THEN w.attacker_orders ELSE w.defender_orders END AS orders,
                COALESCE((SELECT jsonb_agg(jsonb_build_object('id',u.id,'username',u.username) ORDER BY u.username)
                 FROM alliance_members m JOIN users u ON u.id=m.user_id
                 WHERE m.alliance_id=other.id AND u.universe_id=other.universe_id AND u.privacy_erased_at IS NULL
                   AND NOT u.privacy_erasure_pending AND NOT u.privacy_restriction_active),'[]'::jsonb) AS enemies
             FROM alliance_wars w JOIN alliances own ON own.id=$1
             JOIN alliances other ON other.id IN (w.attacker_alliance_id,w.defender_alliance_id)
               AND other.id<>own.id AND other.disbanded_at IS NULL AND other.universe_id=own.universe_id
             WHERE own.id IN (w.attacker_alliance_id,w.defender_alliance_id) AND w.status <> 'ended' AND w.ends_at>now()",
             &[&alliance]
        ).await?.iter().map(|r|json!({"warId":r.get::<_,i32>("id"), "orders":r.get::<_,String>("orders"),
            "enemies":r.get::<_,Value>("enemies")})).collect();
        let reports:Vec<Value>=tx.query(
            "SELECT r.id,r.target_owner_id,r.target_galaxy,r.target_system,r.target_position,r.target_kind,
                    unix_seconds(r.created_at) AS created_at, target.username, spy.username AS author
             FROM espionage_reports r JOIN alliances a ON a.id=r.shared_alliance_id AND a.universe_id=r.universe_id
             JOIN users target ON target.id=r.target_owner_id AND target.privacy_erased_at IS NULL
             JOIN users spy ON spy.id=r.spy_id AND spy.privacy_erased_at IS NULL
             WHERE a.id=$1 AND NOT spy.privacy_erasure_pending AND NOT spy.privacy_restriction_active
                AND NOT target.privacy_erasure_pending AND NOT target.privacy_restriction_active
             ORDER BY r.created_at DESC,r.id DESC LIMIT 100", &[&alliance]
        ).await?.iter().map(|r|json!({"reportId":r.get::<_,i32>("id"),"createdAt":r.get::<_,i64>("created_at"),
            "username":r.get::<_,String>("username"),"author":r.get::<_,String>("author"),
            "targetId":r.get::<_,i32>("target_owner_id"),"galaxy":r.get::<_,i32>("target_galaxy"),
            "system":r.get::<_,i32>("target_system"),"position":r.get::<_,i32>("target_position"),
            "kind":r.get::<_,String>("target_kind")})).collect();
        tx.commit().await?;
        Ok(json!({"allianceId":alliance, "fronts":fronts,"reports":reports}))
    }

    pub async fn set_alliance_orders(
        &self,
        user: i32,
        alliance: i32,
        war: i32,
        orders: &str,
        previous: &str,
    ) -> AllianceResult<()> {
        let text = game_alliance::check_text(orders, 1000).map_err(AllianceError::Invalid)?;
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let actor = lock_actor(&tx, user, None).await?;
        if actor.alliance_id != alliance {
            return Err(AllianceError::NotMember);
        }
        if !actor.rights.contains(&AllianceRight::DeclareWar) {
            actor.require(AllianceRight::ManageDiplomacy)?;
        }
        let changed=tx.execute(
            "UPDATE alliance_wars SET attacker_orders=CASE WHEN attacker_alliance_id=$1 THEN $3 ELSE attacker_orders END,
              defender_orders=CASE WHEN defender_alliance_id=$1 THEN $3 ELSE defender_orders END
             WHERE id=$2 AND status<>'ended' AND ends_at>now()
               AND ((attacker_alliance_id=$1 AND attacker_orders=$4) OR (defender_alliance_id=$1 AND defender_orders=$4))",
            &[&alliance,&war,&text,&previous]).await?;
        if changed == 0 {
            return Err(AllianceError::Conflict("The war or orders have changed"));
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn publish_alliance_relations(
        &self,
        user: i32,
        alliance: i32,
        enabled: bool,
    ) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let actor = lock_actor(&tx, user, None).await?;
        if actor.alliance_id != alliance {
            return Err(AllianceError::NotMember);
        }
        actor.require(AllianceRight::ManageDiplomacy)?;
        tx.execute(
            "UPDATE alliances SET publish_relations=$2 WHERE id=$1",
            &[&alliance, &enabled],
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn share_alliance_intelligence(
        &self,
        user: i32,
        alliance: i32,
        report: i32,
        enabled: bool,
    ) -> AllianceResult<()> {
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let actor = lock_actor(&tx, user, None).await?;
        if actor.alliance_id != alliance {
            return Err(AllianceError::NotMember);
        }
        let changed=tx.execute(
            "UPDATE espionage_reports r SET shared_alliance_id=CASE WHEN $4 THEN a.id END
             FROM alliances a WHERE a.id=$1 AND r.universe_id=a.universe_id AND r.spy_id=$2 AND r.id=$3",
            &[&alliance,&user,&report,&enabled]).await?;
        if changed == 0 {
            return Err(AllianceError::NotFound("Report"));
        }
        tx.commit().await?;
        Ok(())
    }
}
