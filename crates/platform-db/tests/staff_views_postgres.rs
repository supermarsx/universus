//! Read-only player views, with the staff account here and on another shard.
mod payment_support;

use payment_support::sign_up;
use platform_auth::Permission;
use platform_db::{
    AuthSessionCreateInput, Database, ShardConnection, ShardRouter, StaffActor, StaffChange,
    StaffError, StaffRequest,
};
use platform_testkit::TestDatabase;

async fn signed_in(db: &TestDatabase, user: i32) -> StaffActor {
    let session = platform_auth::generate_secure_id();
    db.database()
        .create_auth_session(AuthSessionCreateInput {
            account_id: user.to_string(),
            session_id: session.clone(),
            family_id: platform_auth::generate_secure_id(),
            refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
            refresh_expiry_seconds: 86_400,
            max_active_sessions: 5,
            device_label: None,
            ip_digest: None,
            user_agent_digest: None,
            account_throttle_digest: vec![1; 32],
        })
        .await
        .unwrap();
    db.open_staff_session(&session).await;
    StaffActor::session(user, &session, None)
}

async fn start(db: &Database, actor: &StaffActor, user_id: i32) -> Result<String, StaffError> {
    let answer = db
        .staff_change(
            actor,
            &StaffRequest {
                command_id: platform_auth::generate_secure_id()[..20].to_string(),
                reason: Some("Investigate a support request".to_owned()),
                change: StaffChange::StartView { user_id },
            },
        )
        .await?;
    db.issue_staff_view_code(actor, answer["viewId"].as_i64().unwrap())
        .await
}

async fn check_scope(remote: bool) {
    let home = TestDatabase::create().await;
    let away = if remote {
        Some(TestDatabase::create().await)
    } else {
        None
    };
    let target = away.as_ref().unwrap_or(&home);
    let here = target.database();
    let staff = home.database();
    let client = home.client().await;
    let (player, universe) = sign_up(&here, &target.client().await, "ViewerTarget").await;
    // User numbers on separate shards must be distinct.
    if remote {
        sign_up(&staff, &client, "Other").await;
    }
    let (id, _) = sign_up(&staff, &client, "Helper").await;
    client.batch_execute(
        "INSERT INTO roles (name) VALUES ('custom_viewer');
         INSERT INTO role_permissions (role_id, permission_id)
         SELECT roles.id, permissions.id FROM roles, permissions
         WHERE roles.name = 'custom_viewer' AND permissions.name IN ('user:read','user:impersonate')"
    ).await.unwrap();
    home.grant_staff_role(id, "custom_viewer").await;
    let session = signed_in(&home, id).await;
    let shards = away.as_ref().map(|away| {
        ShardRouter::connect(
            Some(&home.connection_url()),
            &[
                ShardConnection {
                    shard_id: "home".into(),
                    database_url: home.connection_url(),
                },
                ShardConnection {
                    shard_id: "away".into(),
                    database_url: away.connection_url(),
                },
            ],
            vec![7; 32],
        )
        .unwrap()
    });
    let actor = if remote {
        session.introduce(&staff, &here).await.unwrap();
        session.visiting("home", &staff)
    } else {
        session.clone()
    };
    let access = staff.staff_access(&session).await.unwrap().unwrap();
    assert!(!access
        .permission_names()
        .iter()
        .any(|name| name == "user:impersonate"));
    assert_eq!(
        start(&here, &actor, player).await,
        Err(StaffError::PermissionDenied)
    );
    let grant = "INSERT INTO staff_role_grants (user_id, role_id, universe_id, reason)
         SELECT $1,id,$2,'test' FROM roles WHERE name = 'super_game_master'";
    client
        .execute(grant, &[&id, &(universe + 1)])
        .await
        .unwrap();
    let access = staff.staff_access(&session).await.unwrap().unwrap();
    assert!(access.allows_in(Permission::UserImpersonate, universe + 1));
    assert!(!access.allows_in(Permission::UserImpersonate, universe));
    assert!(here
        .staff_view_targets(&actor, &[player])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        start(&here, &actor, player).await,
        Err(StaffError::PermissionDenied)
    );
    client.execute(grant, &[&id, &universe]).await.unwrap();
    assert_eq!(
        here.staff_view_targets(&actor, &[id, player])
            .await
            .unwrap(),
        [player].into()
    );
    let code = start(&here, &actor, player).await.unwrap();
    let view = here
        .open_staff_view(&code, shards.as_ref())
        .await
        .unwrap()
        .unwrap();
    let person = player.to_string();
    let live = || here.live_staff_view(&person, Some(universe), &view.view_id, shards.as_ref());
    assert_eq!(live().await.unwrap().unwrap().1.role, "player");
    // Revoking only the scoped grant stops the view despite the other
    // universe's SGM grant and the global custom role.
    client
        .execute(
            "DELETE FROM staff_role_grants WHERE user_id = $1 AND universe_id = $2",
            &[&id, &universe],
        )
        .await
        .unwrap();
    assert!(live().await.unwrap().is_none());
    client.execute(grant, &[&id, &universe]).await.unwrap();
    assert!(live().await.unwrap().is_some());
    client.batch_execute(
        "DELETE FROM role_permissions WHERE role_id=(SELECT id FROM roles WHERE name='super_game_master')
         AND permission_id=(SELECT id FROM permissions WHERE name='user:impersonate')"
    ).await.unwrap();
    assert!(live().await.unwrap().is_none());
    assert_eq!(
        start(&here, &actor, player).await,
        Err(StaffError::PermissionDenied)
    );
}

#[tokio::test]
async fn local_views_require_an_eligible_role_with_the_permission() {
    check_scope(false).await;
}

#[tokio::test]
async fn visiting_views_recheck_the_universe_grant_at_home() {
    check_scope(true).await;
}

#[tokio::test]
async fn superadmin_wildcard_remains_valid_but_a_custom_role_cannot_hold_it() {
    let db = TestDatabase::create().await;
    let here = db.database();
    let client = db.client().await;
    let (player, _) = sign_up(&here, &client, "Target").await;
    let (id, _) = sign_up(&here, &client, "Boss").await;
    db.grant_staff_role(id, "superadmin").await;
    let actor = signed_in(&db, id).await;
    let code = start(&here, &actor, player).await.unwrap();
    assert!(here.open_staff_view(&code, None).await.unwrap().is_some());
    client
        .execute("INSERT INTO roles (name) VALUES ('custom_viewer')", &[])
        .await
        .unwrap();
    let refused = client
        .execute(
            "INSERT INTO role_permissions (role_id,permission_id) SELECT roles.id, permissions.id
         FROM roles,permissions WHERE roles.name='custom_viewer' AND permissions.name='*'",
            &[],
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code().unwrap().code(), "42501");
}

#[tokio::test]
async fn an_unused_code_cannot_outlive_the_grant_that_opened_the_view() {
    let db = TestDatabase::create().await;
    let here = db.database();
    let client = db.client().await;
    let (player, _) = sign_up(&here, &client, "Target").await;
    let (id, _) = sign_up(&here, &client, "Helper").await;
    db.grant_staff_role(id, "super_game_master").await;
    db.grant_staff_role(id, "game_master").await;
    let actor = signed_in(&db, id).await;
    client.execute(
        "UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '2 hours' WHERE user_id = $1", &[&id]
    ).await.unwrap();
    assert_eq!(
        start(&here, &actor, player).await,
        Err(StaffError::StepUpRequired)
    );
    client
        .execute(
            "UPDATE auth_sessions SET authenticated_at = now() WHERE user_id = $1",
            &[&id],
        )
        .await
        .unwrap();
    let code = start(&here, &actor, player).await.unwrap();
    client
        .execute(
            "DELETE FROM staff_role_grants WHERE user_id = $1
         AND role_id = (SELECT id FROM roles WHERE name='super_game_master')",
            &[&id],
        )
        .await
        .unwrap();
    assert!(here.open_staff_view(&code, None).await.unwrap().is_none());
}
