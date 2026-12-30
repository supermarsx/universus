use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::authorization::{ActorPolicy, RouteAuthorization, ROUTE_AUTHORIZATION};
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

#[derive(Clone, Copy, Debug)]
enum TestActor {
    Anonymous,
    Player,
    OtherPlayer,
    Moderator,
    Admin,
    SuperAdmin,
    Service,
}

impl TestActor {
    const ALL: [Self; 7] = [
        Self::Anonymous,
        Self::Player,
        Self::OtherPlayer,
        Self::Moderator,
        Self::Admin,
        Self::SuperAdmin,
        Self::Service,
    ];

    fn subject(self) -> Option<&'static str> {
        match self {
            Self::Anonymous => None,
            Self::Player | Self::Moderator => Some("101"),
            Self::OtherPlayer => Some("202"),
            // Staff playing in a universe also have numeric player IDs.
            Self::Admin => Some("103"),
            Self::SuperAdmin => Some("104"),
            Self::Service => Some("service-1"),
        }
    }

    fn role(self) -> Option<&'static str> {
        match self {
            Self::Anonymous => None,
            Self::Player | Self::OtherPlayer => Some("player"),
            Self::Moderator => Some("moderator"),
            Self::Admin => Some("admin"),
            Self::SuperAdmin => Some("superadmin"),
            Self::Service => Some("service"),
        }
    }
}

fn app() -> axum::Router {
    build_router_with_dependencies("app-api-gateway", None, AccountRepository::in_memory())
}

fn token(actor: TestActor, service_scope: Option<&str>) -> Option<String> {
    let (Some(subject), Some(role)) = (actor.subject(), actor.role()) else {
        return None;
    };
    let config = platform_auth::AuthConfig::from_env();
    if matches!(actor, TestActor::Service) {
        return platform_auth::generate_service_token(
            &config,
            subject,
            "universus",
            &[service_scope.unwrap_or("test.unscoped")],
            3_600,
        )
        .ok();
    }
    platform_auth::generate_token(
        &config,
        subject,
        &format!("{role}-{subject}"),
        role,
        Some(1),
    )
    .ok()
}

fn concrete_path(template: &str) -> String {
    template
        .split('/')
        .map(|segment| match segment {
            ":user_id" => "101",
            ":achievement_id" | ":badge_id" | ":reward_id" | ":notification_id" => "1",
            ":fleet_id" => "f-1001",
            ":planet_id" => "1",
            ":moon_id" => "101",
            ":message_id" => "m-001",
            ":target_identifier" => "blocked-user",
            ":tech_id" => "energyTechnology",
            ":category" => "general",
            ":galaxy" | ":system" | ":position" | ":id" | ":group_id" => "1",
            ":key" => "universe.speed",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn actor_is_allowed(policy: ActorPolicy, actor: TestActor) -> bool {
    match policy {
        ActorPolicy::Public => true,
        ActorPolicy::Player => matches!(
            actor,
            TestActor::Player
                | TestActor::OtherPlayer
                | TestActor::Moderator
                | TestActor::Admin
                | TestActor::SuperAdmin
        ),
        ActorPolicy::Admin => matches!(actor, TestActor::Admin | TestActor::SuperAdmin),
        ActorPolicy::SuperAdmin => matches!(actor, TestActor::SuperAdmin),
        ActorPolicy::Service { .. } => matches!(actor, TestActor::Service),
        ActorPolicy::AdminOrService { .. } => matches!(
            actor,
            TestActor::Admin | TestActor::SuperAdmin | TestActor::Service
        ),
        ActorPolicy::SelfOrAdminPath { .. } => matches!(
            actor,
            TestActor::Player | TestActor::Moderator | TestActor::Admin | TestActor::SuperAdmin
        ),
    }
}

async fn call(app: &axum::Router, rule: &RouteAuthorization, actor: TestActor) -> StatusCode {
    let mut builder = Request::builder()
        .method(rule.method)
        .uri(concrete_path(rule.path))
        .header("content-type", "application/json");
    let service_scope = match rule.policy {
        ActorPolicy::Service { scope } | ActorPolicy::AdminOrService { scope } => Some(scope),
        _ => None,
    };
    if let Some(token) = token(actor, service_scope) {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(builder.body(Body::from("{}")).expect("request"))
        .await
        .expect("gateway response");
    if rule.path == "/api/auth/passkeys/register/options" && actor_is_allowed(rule.policy, actor) {
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
            "step_up_required"
        );
        return StatusCode::FORBIDDEN;
    }
    response.status()
}

#[tokio::test]
async fn every_route_enforces_the_complete_actor_matrix() {
    let app = app();
    let mut assertions = 0usize;
    for rule in ROUTE_AUTHORIZATION {
        for actor in TestActor::ALL {
            let status = call(&app, rule, actor).await;
            let allowed = actor_is_allowed(rule.policy, actor);
            if allowed {
                if !matches!(rule.path, "/api/auth/me" | "/api/account/profile") {
                    assert_ne!(
                        status,
                        StatusCode::UNAUTHORIZED,
                        "allowed actor {actor:?} was unauthorized for {} {} ({:?})",
                        rule.method,
                        rule.path,
                        rule.policy
                    );
                }
                if rule.path != "/api/auth/passkeys/register/options" {
                    assert_ne!(
                        status,
                        StatusCode::FORBIDDEN,
                        "allowed actor {actor:?} was forbidden for {} {} ({:?})",
                        rule.method,
                        rule.path,
                        rule.policy
                    );
                }
                assert_ne!(
                    status,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "allowed route was missing policy for actor {actor:?} on {} {} ({:?})",
                    rule.method,
                    rule.path,
                    rule.policy
                );
            } else if matches!(actor, TestActor::Anonymous) {
                assert_eq!(
                    status,
                    StatusCode::UNAUTHORIZED,
                    "anonymous policy drift for {} {} ({:?})",
                    rule.method,
                    rule.path,
                    rule.policy
                );
            } else {
                assert_eq!(
                    status,
                    StatusCode::FORBIDDEN,
                    "role policy drift for actor {actor:?} on {} {} ({:?})",
                    rule.method,
                    rule.path,
                    rule.policy
                );
            }
            assertions += 1;
        }
    }

    assert_eq!(assertions, ROUTE_AUTHORIZATION.len() * TestActor::ALL.len());
}

async fn direct_request(method: &str, uri: &str, actor: TestActor, body: &str) -> StatusCode {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    let service_scope = if uri.contains("/api/achievements/user/") {
        Some("achievements.write")
    } else if uri == "/api/notifications" && method == "POST" {
        Some("notifications.write")
    } else if uri.contains("/api/shards/messages/") {
        Some("shards.messages.write")
    } else if uri == "/api/shards/servers/register" {
        Some("shards.servers.register")
    } else {
        None
    };
    if let Some(token) = token(actor, service_scope) {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    app()
        .oneshot(builder.body(Body::from(body.to_string())).expect("request"))
        .await
        .expect("gateway response")
        .status()
}

async fn request_with_token(method: &str, uri: &str, token: &str, body: &str) -> StatusCode {
    app()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::from(body.to_string()))
                .expect("request"),
        )
        .await
        .expect("gateway response")
        .status()
}

#[tokio::test]
async fn signed_subject_owns_achievement_paths_and_admins_may_inspect() {
    // Admitted, and then there is no database here. See rankings_postgres.rs.
    assert_eq!(
        direct_request(
            "GET",
            "/api/achievements/user/101/achievements",
            TestActor::Player,
            "",
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        direct_request(
            "GET",
            "/api/achievements/user/101/achievements",
            TestActor::OtherPlayer,
            "",
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        direct_request(
            "GET",
            "/api/achievements/user/202/achievements",
            TestActor::OtherPlayer,
            "",
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        direct_request(
            "GET",
            "/api/achievements/user/202/achievements",
            TestActor::Moderator,
            "",
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        direct_request(
            "GET",
            "/api/achievements/user/202/achievements",
            TestActor::Admin,
            "",
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn query_and_body_user_selectors_cannot_escape_the_signed_subject() {
    for uri in [
        "/api/notifications?userId=202",
        "/api/notifications/unread-count?userId=202",
        "/api/notifications/preferences?userId=202",
        "/api/notifications/read-all?userId=202",
    ] {
        let method = if uri.contains("read-all") {
            "POST"
        } else {
            "GET"
        };
        assert_eq!(
            direct_request(method, uri, TestActor::Player, "{}").await,
            StatusCode::FORBIDDEN,
            "selector escaped on {uri}"
        );
        assert_ne!(
            direct_request(method, uri, TestActor::Admin, "{}").await,
            StatusCode::FORBIDDEN,
            "admin inspection unexpectedly denied on {uri}"
        );
    }

    assert_eq!(
        direct_request(
            "PUT",
            "/api/notifications/preferences/combat",
            TestActor::Player,
            r#"{"userId":202,"enabled":true}"#,
        )
        .await,
        StatusCode::FORBIDDEN
    );
}

/// Only recyclers collect debris and only destroyed ships leave it (DEB-001,
/// DEB-003), so no request may do either, whoever asks.
#[tokio::test]
async fn debris_cannot_be_claimed_or_generated_by_request() {
    for (method, uri) in [
        ("POST", "/api/debris/11/claim"),
        ("GET", "/api/debris/claims/my"),
    ] {
        for actor in [TestActor::Player, TestActor::Service, TestActor::SuperAdmin] {
            assert_eq!(
                direct_request(method, uri, actor, r#"{"collectorId":101}"#).await,
                StatusCode::NOT_FOUND,
                "{method} {uri}"
            );
        }
    }
    // This address also matches `GET /api/debris/:id`, so the router does not
    // answer 404 by itself. No route accepts the method.
    assert!(!ROUTE_AUTHORIZATION.iter().any(|rule| rule.method == "POST"
        && ["/api/debris/generate", "/api/debris/:id"].contains(&rule.path)));
    let status = direct_request("POST", "/api/debris/generate", TestActor::SuperAdmin, "{}").await;
    assert!(!status.is_success(), "{status}");
}

#[tokio::test]
async fn grants_and_internal_writes_accept_only_admin_superadmin_or_service() {
    for actor in [
        TestActor::Anonymous,
        TestActor::Player,
        TestActor::OtherPlayer,
        TestActor::Moderator,
    ] {
        let expected = if matches!(actor, TestActor::Anonymous) {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(
            direct_request(
                "POST",
                "/api/achievements/user/101/achievements/1",
                actor,
                "{}",
            )
            .await,
            expected
        );
    }

    let status = direct_request(
        "POST",
        "/api/achievements/user/101/achievements/1",
        TestActor::Service,
        "{}",
    )
    .await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::FORBIDDEN);
}

/// Staff give achievements, badges and rewards only on the admin site, where the
/// reason, the second person and the own household are checked (ACT-020). Whoever
/// adds a route for staff here has to say that it gives no player anything.
#[tokio::test]
async fn staff_give_nothing_through_the_player_api() {
    const GIVES_NO_PLAYER_ANYTHING: &[&str] = &[
        "DELETE /api/universe/:id/merge",
        "PATCH /api/universe/:id/announcement",
        "PATCH /api/universe/:id/lifecycle",
        "PATCH /api/universe/:id/merge",
        "PATCH /api/universe/:id/registration",
        "PATCH /api/universe/:id/speed",
        "POST /api/config/categories/:category/reset",
        "POST /api/config/game-config/refresh",
        "POST /api/config/parameters/:key/reset",
        "POST /api/notifications",
        "POST /api/shards/messages/enqueue",
        "POST /api/shards/messages/requeue-failed",
        "POST /api/shards/servers/register",
        // Only asks the shard of the account whether a change is allowed.
        "POST /api/staff-changes",
        "POST /api/staff-changes/outcome",
        "POST /api/universe/:id/maintenance/start",
        "POST /api/universe/:id/maintenance/stop",
        "POST /api/universe/:id/merge/announcement",
        "POST /api/universe/:id/seed",
        "POST /api/universe/create",
        "PUT /api/config/parameters/:key",
    ];
    let mut served: Vec<String> = ROUTE_AUTHORIZATION
        .iter()
        .filter(|rule| {
            rule.method != "GET"
                && matches!(
                    rule.policy,
                    ActorPolicy::Admin
                        | ActorPolicy::SuperAdmin
                        | ActorPolicy::AdminOrService { .. }
                        | ActorPolicy::SelfOrAdminPath { .. }
                )
        })
        .map(|rule| format!("{} {}", rule.method, rule.path))
        .collect();
    served.sort();
    assert_eq!(served, GIVES_NO_PLAYER_ANYTHING);

    for path in ["achievements", "badges", "rewards"] {
        for actor in [TestActor::Admin, TestActor::SuperAdmin] {
            assert_eq!(
                direct_request(
                    "POST",
                    &format!("/api/achievements/user/101/{path}/1"),
                    actor,
                    "{}",
                )
                .await,
                StatusCode::FORBIDDEN,
                "{path}"
            );
        }
    }
}

#[tokio::test]
async fn service_scope_does_not_cross_internal_writers_or_inherit_player_access() {
    let config = platform_auth::AuthConfig::from_env();
    let token = platform_auth::generate_service_token(
        &config,
        "notifications-worker",
        "universus",
        &["notifications.write"],
        3_600,
    )
    .expect("scoped service token");

    let own_writer = request_with_token(
        "POST",
        "/api/notifications",
        &token,
        r#"{"userId":101,"category":"system","title":"test","message":"test"}"#,
    )
    .await;
    assert_ne!(own_writer, StatusCode::UNAUTHORIZED);
    assert_ne!(own_writer, StatusCode::FORBIDDEN);

    assert_eq!(
        request_with_token(
            "POST",
            "/api/achievements/user/101/achievements/1",
            &token,
            "{}",
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request_with_token("GET", "/api/users/me", &token, "").await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn refresh_token_is_never_accepted_by_gateway_api_authorization() {
    let refresh = platform_auth::generate_refresh_token(
        &platform_auth::AuthConfig::from_env(),
        "gateway-user",
    )
    .expect("refresh token");
    assert_eq!(
        request_with_token("GET", "/api/users/me", &refresh, "").await,
        StatusCode::UNAUTHORIZED
    );
}

/// What it answers is in rankings_postgres.rs: it all comes from the database.
#[tokio::test]
async fn users_me_admits_signed_claims_and_invents_nothing_without_a_database() {
    let token = token(TestActor::Admin, None).expect("admin token");
    assert_eq!(
        request_with_token("GET", "/api/users/me", &token, "").await,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn a_wrong_method_is_405_and_an_unknown_path_404() {
    let app = app();
    for (method, path, expected, allow) in [
        // Removed, but its path still fits the route of one debris field.
        ("POST", "/api/debris/generate", 405, Some("GET, HEAD")),
        ("DELETE", "/api/planets", 405, Some("GET, HEAD")),
        ("POST", "/api/debris/1/claim", 404, None),
        ("GET", "/api/debris/claims/my", 404, None),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .expect("request");
        let answer = app.clone().oneshot(request).await.expect("answer");
        assert_eq!(answer.status().as_u16(), expected, "{method} {path}");
        let allowed = answer
            .headers()
            .get("allow")
            .map(|value| value.to_str().unwrap());
        assert_eq!(allowed, allow, "{method} {path}");
    }
}
