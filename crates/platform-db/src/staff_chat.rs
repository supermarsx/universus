//! Internal rooms. Never use player chat tables, feeds or moderation searches.
use crate::{
    Database, StaffAccess, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffTarget,
};
use platform_auth::Permission;
use serde_json::{json, Value};
use tokio_postgres::Row;

fn room(id: i64, name: &str, universe: &str) -> Value {
    json!({"id":id,"name":name,"universeId":id/100,"universeName":universe,"isGeneral":id%100==0})
}

fn line(row: &Row, user: i32) -> Value {
    json!({"id":row.get::<_,i64>("id"), "name":row.get::<_,Option<&str>>("username").unwrap_or("—"),
        "text":row.get::<_, &str>("text"), "sentAt":row.get::<_,i64>("sent"),
        "mine":row.get::<_,i32>("user_id")==user})
}

fn author(actor: &StaffActor, command: &str) -> Result<i32, StaffError> {
    if actor.is_mcp() {
        return Err(StaffError::PermissionDenied);
    }
    if !(1..=64).contains(&command.len())
        || !command
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':'))
    {
        return Err(StaffError::Invalid("command_id"));
    }
    actor.user_id().ok_or(StaffError::PermissionDenied)
}

// Serialize writes per universe, including the duplicate check, so a client
// advancing its cursor never skips an earlier, not yet committed message.
async fn lock_scope(action: &StaffAction<'_>, scope: i64) -> Result<String, StaffError> {
    let tx = action.transaction();
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended('staff chat ' || $1::BIGINT::TEXT,0))",
        &[&scope],
    )
    .await?;
    tx.query_opt(
        "SELECT name FROM universes WHERE id=$1 AND id>0 AND merged_into IS NULL FOR SHARE",
        &[&scope],
    )
    .await?
    .map(|r| r.get(0))
    .ok_or(StaffError::NotFound)
}

impl Database {
    pub async fn staff_channels(&self, access: &StaffAccess) -> Result<Value, StaffError> {
        let db = self.pool.get().await?;
        let mut scopes = vec![];
        let mut channels = vec![];
        let mut allowed = vec![];
        for r in db
            .query(
                "SELECT id,name FROM universes WHERE id>0 AND merged_into IS NULL ORDER BY id",
                &[],
            )
            .await?
        {
            let id: i64 = r.get(0);
            if !access.allows_in(Permission::StaffChat, id) {
                continue;
            }
            let name: &str = r.get(1);
            allowed.push(id);
            scopes.push(json!({"id":id,"name":name,"canCreate":access.allows_in(Permission::AdminManage,id)}));
            channels.push(room(id * 100, "General", name));
        }
        for r in db.query(
            "SELECT c.id,c.name,u.name,c.archived,c.revision FROM staff_chat_channels c JOIN universes u ON u.id=c.scope_id
            WHERE scope_id=ANY($1) AND u.merged_into IS NULL ORDER BY c.id",
            &[&allowed],
        ).await? {
            let mut channel = room(r.get(0),r.get(1),r.get(2));
            channel["archived"]=json!(r.get::<_,bool>(3));
            channel["revision"]=json!(r.get::<_,i32>(4));
            channels.push(channel);
        }
        Ok(json!({"channels":channels,"scopes":scopes}))
    }

    pub async fn create_staff_channel(
        &self,
        actor: &StaffActor,
        scope: i64,
        name: &str,
        command: &str,
    ) -> Result<Value, StaffError> {
        let user = author(actor, command)?;
        let name = name.trim();
        if !(1..=48).contains(&name.chars().count()) || name.chars().any(char::is_control) {
            return Err(StaffError::Invalid("staff_chat_name"));
        }
        let mut client = self.pool.get().await?;
        let mut action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "staff.chat.create",
                permission: Permission::AdminManage,
                destructive: false,
                reason: None,
                target: StaffTarget::in_universe(
                    scope,
                    "staff_chat_channel",
                    format!("{user}:{command}"),
                    None,
                ),
            },
        )
        .await?;
        if !action.also_holds(Permission::StaffChat).await? {
            return Err(StaffError::PermissionDenied);
        }
        let universe = lock_scope(&action, scope).await?;
        let tx = action.transaction();
        if let Some(r) = tx.query_opt(
            "SELECT id,name FROM staff_chat_channels WHERE scope_id=$1 AND creator_id=$2 AND command_id=$3",
            &[&scope, &user, &command],
        ).await? {
            if r.get::<_, &str>(1) != name {
                return Err(StaffError::Conflict("command_id_reused"));
            }
            return Ok(json!({"channel":room(r.get(0),name, &universe)}))
        }
        let r = tx.query_one(
            "SELECT count(*),coalesce(bool_or(lower(name)=lower($2)),false) FROM staff_chat_channels WHERE scope_id=$1",
            &[&scope, &name],
        ).await?;
        if name.eq_ignore_ascii_case("General") || r.get::<_, bool>(1) {
            return Err(StaffError::Conflict("staff_chat_name_taken"));
        }
        let n: i64 = r.get(0);
        if n >= 31 {
            return Err(StaffError::Conflict("staff_chat_full"));
        }
        let id = scope * 100 + n + 1;
        tx.execute(
            "INSERT INTO staff_chat_channels(id,scope_id,name,creator_id,command_id) VALUES($1,$2,$3,$4,$5)",
            &[&id, &scope, &name, &user, &command],
        ).await?;
        action.set_target_id(id);
        action.finish(None, Some(json!({"channelId":id}))).await?;
        Ok(json!({"channel":room(id,name, &universe)}))
    }

    /// Room zero is synthetic. A change targets an existing custom room and
    /// its exact revision, under the same lock as creation and posting.
    pub async fn edit_staff_channel(
        &self,
        actor: &StaffActor,
        scope: i64,
        id: i64,
        revision: i32,
        name: &str,
        archived: bool,
    ) -> Result<Value, StaffError> {
        if actor.is_mcp() || actor.user_id().is_none() {
            return Err(StaffError::PermissionDenied);
        }
        if scope <= 0 || id / 100 != scope || id % 100 == 0 {
            return Err(StaffError::NotFound);
        }
        let name = name.trim();
        if !(1..=48).contains(&name.chars().count()) || name.chars().any(char::is_control) {
            return Err(StaffError::Invalid("staff_chat_name"));
        }
        let mut client = self.pool.get().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "staff.chat.edit",
                permission: Permission::AdminManage,
                destructive: false,
                reason: None,
                target: StaffTarget::in_universe(scope, "staff_chat_channel", id, None),
            },
        )
        .await?;
        if !action.also_holds(Permission::StaffChat).await? {
            return Err(StaffError::PermissionDenied);
        }
        let universe = lock_scope(&action, scope).await?;
        let tx = action.transaction();
        let row = tx
            .query_opt(
                "SELECT name,archived,revision FROM staff_chat_channels
            WHERE scope_id=$1 AND id=$2 FOR UPDATE",
                &[&scope, &id],
            )
            .await?
            .ok_or(StaffError::NotFound)?;
        let old_name: &str = row.get(0);
        let old_archived: bool = row.get(1);
        let version: i32 = row.get(2);
        let mut channel = room(id, name, &universe);
        channel["archived"] = json!(archived);
        channel["revision"] = json!(version);
        if name == old_name && archived == old_archived {
            return Ok(json!({"channel":channel}));
        }
        if version != revision {
            return Err(StaffError::Conflict("staff_chat_changed"));
        }
        if name.eq_ignore_ascii_case("General") || tx.query_opt(
            "SELECT 1 FROM staff_chat_channels WHERE scope_id=$1 AND id<>$2 AND lower(name)=lower($3)",&[&scope,&id,&name]
        ).await?.is_some(){return Err(StaffError::Conflict("staff_chat_name_taken"));}
        tx.execute(
            "UPDATE staff_chat_channels SET name=$2,archived=$3,revision=revision+1 WHERE id=$1",
            &[&id, &name, &archived],
        )
        .await?;
        channel["revision"] = json!(version + 1);
        action
            .finish(
                Some(json!({"name":old_name,"archived":old_archived})),
                Some(json!({"name":name,"archived":archived})),
            )
            .await?;
        Ok(json!({"channel":channel}))
    }

    pub async fn staff_lines(
        &self,
        access: &StaffAccess,
        channel: i64,
        after: i64,
    ) -> Result<Value, StaffError> {
        let scope = channel / 100;
        if scope <= 0 || !access.allows_in(Permission::StaffChat, scope) {
            return Err(StaffError::NotFound);
        }
        let db = self.pool.get().await?;
        db.query_opt(
            "SELECT 1 FROM universes WHERE id=$1 AND merged_into IS NULL AND
            ($2::BIGINT%100=0 OR EXISTS (SELECT 1 FROM staff_chat_channels WHERE id=$2))",
            &[&scope, &channel],
        )
        .await?
        .ok_or(StaffError::NotFound)?;
        let after = after.max(0);
        let rows = db.query(
            "WITH recent AS (
            SELECT id,user_id,text,sent_at FROM staff_chat_lines WHERE channel_id=$1 AND id>$2
            ORDER BY id DESC LIMIT CASE WHEN $2=0 THEN 50 ELSE 500 END
        ) SELECT r.*,u.username,floor(extract(epoch FROM sent_at))::BIGINT AS sent FROM recent r LEFT JOIN users u ON u.id=r.user_id
            ORDER BY CASE WHEN $2=0 THEN -r.id ELSE r.id END LIMIT 51",
            &[&channel, &after],
        ).await?;
        let mut lines: Vec<_> = rows
            .iter()
            .take(50)
            .map(|r| line(r, access.user_id))
            .collect();
        if after == 0 {
            lines.reverse();
        }
        Ok(json!({"lines":lines,"hasMore":after>0 && rows.len()>50}))
    }

    pub async fn send_staff_line(
        &self,
        actor: &StaffActor,
        channel: i64,
        text: &str,
        command: &str,
    ) -> Result<Value, StaffError> {
        let user = author(actor, command)?;
        let scope = channel / 100;
        let text = text.trim();
        if !(1..=1000).contains(&text.chars().count())
            || text.chars().any(|c| c.is_control() && c != '\n')
        {
            return Err(StaffError::Invalid("staff_chat_text"));
        }
        let mut client = self.pool.get().await?;
        let mut action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "staff.chat.send",
                permission: Permission::StaffChat,
                destructive: false,
                reason: None,
                target: StaffTarget::in_universe(
                    scope,
                    "staff_chat_line",
                    format!("{user}:{command}"),
                    None,
                ),
            },
        )
        .await?;
        lock_scope(&action, scope).await?;
        let tx = action.transaction();
        if channel % 100 != 0 {
            let room = tx
                .query_opt(
                    "SELECT archived FROM staff_chat_channels WHERE id=$1",
                    &[&channel],
                )
                .await?
                .ok_or(StaffError::NotFound)?;
            if room.get::<_, bool>(0) {
                return Err(StaffError::Conflict("staff_chat_archived"));
            }
        }
        if let Some(r) = tx.query_opt(
            "SELECT l.*,u.username,floor(extract(epoch FROM l.sent_at))::BIGINT AS sent FROM staff_chat_lines l
            LEFT JOIN users u ON u.id=l.user_id WHERE l.scope_id=$1 AND l.user_id=$2 AND l.command_id=$3",
            &[&scope, &user, &command],
        ).await? {
            if r.get::<_, &str>("text") != text || r.get::<_, i64>("channel_id") != channel {
                return Err(StaffError::Conflict("command_id_reused"));
            }
            return Ok(json!({"line":line(&r,user)}))
        }
        if tx.query_opt(
            "SELECT 1 FROM staff_chat_lines WHERE scope_id=$1 AND user_id=$2 AND sent_at>now()-interval '10 seconds' OFFSET 9 LIMIT 1",
            &[&scope, &user],
        ).await?.is_some() {
            return Err(StaffError::Conflict("staff_chat_wait"))
        }
        let r = tx
            .query_one(
                "INSERT INTO staff_chat_lines(scope_id,channel_id,user_id,text,command_id)
             VALUES ($1,$2,$3,$4,$5)
             RETURNING id,user_id,text,(SELECT username FROM users WHERE id=$3) AS username,
                       floor(extract(epoch FROM sent_at))::BIGINT AS sent",
                &[&scope, &channel, &user, &text, &command],
            )
            .await?;
        let result = line(&r, user);
        action.set_target_id(r.get::<_, i64>("id"));
        action
            .finish(
                None,
                Some(json!({"channelId":channel,"lineId":result["id"]})),
            )
            .await?;
        Ok(json!({"line":result}))
    }
}
