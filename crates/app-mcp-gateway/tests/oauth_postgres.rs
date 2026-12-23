//! Clients that ask a player for access: the whole way with the official
//! client, and what somebody else could try on it.

mod support;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::client_documents::ClientDocuments;
use app_api_gateway::routes::{build_router_with_dependencies, mcp_oauth::ClientAccess};
use axum::{Extension, Router};
use platform_db::{McpClient, ShardConnection, ShardRouter};
use platform_mcp::oauth::{challenge_of, Endpoints};
use platform_testkit::{TestDatabase, TestServer};
use reqwest::StatusCode;
use rmcp::transport::auth::{
    AuthClient, AuthorizationManager, AuthorizationRequest, AuthorizationSession,
};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::ServiceExt;
use serde_json::{json, Value};
use support::signed_in::{call, sign_in, Actor};
use support::{
    call_tool, connect, data, everything, names, player_token, set_policy, staff_token,
    try_connect, Client, Servers,
};

const BACK: &str = "http://127.0.0.1:4711/callback";
const DOCUMENT: &str = "https://app.example/oauth/client.json";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";

/// Both MCP servers, and the API behind the site's page.
struct World {
    db: TestDatabase,
    servers: Servers,
    endpoints: Endpoints,
    site: Router,
}

impl World {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let accounts = AccountRepository::from_environment(Some(db.database()));
        Self::with(db, accounts).await
    }

    async fn with(db: TestDatabase, accounts: AccountRepository) -> Self {
        let first = db.database();
        let (servers, endpoints) =
            Servers::with_client_access(first.clone(), accounts.clone()).await;
        let documents = Arc::new(ClientDocuments::default());
        // As if it had just been fetched: nothing here is on the internet.
        documents.remember(
            McpClient {
                client_id: DOCUMENT.to_string(),
                name: "Published App".to_string(),
                redirect_uris: vec!["http://127.0.0.1/callback".to_string()],
            },
            Duration::from_secs(600),
        );
        let site = build_router_with_dependencies("app-api-gateway", Some(first), accounts).layer(
            Extension(ClientAccess {
                endpoints: Some(endpoints.clone()),
                documents,
            }),
        );
        Self {
            db,
            servers,
            endpoints,
            site,
        }
    }

    async fn run(&self, statement: &str) {
        self.db
            .client()
            .await
            .batch_execute(statement)
            .await
            .expect(statement);
    }

    async fn check(&self, player: &Actor, query: &str) -> (StatusCode, Value) {
        let body = json!({"request": query});
        let (status, answer) = call(
            &self.site,
            "POST",
            "/api/mcp/oauth/check",
            player,
            Some(body),
        )
        .await;
        (StatusCode::from_u16(status.as_u16()).unwrap(), answer)
    }

    async fn approve(&self, player: &Actor, query: &str, scopes: &Value) -> (StatusCode, Value) {
        let (status, shown) = self.check(player, query).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        self.approve_as(player, query, &shown["data"]["client"]["name"], scopes)
            .await
    }

    async fn approve_as(
        &self,
        player: &Actor,
        query: &str,
        name: &Value,
        scopes: &Value,
    ) -> (StatusCode, Value) {
        let body = json!({"request": query, "clientName": name, "scopes": scopes});
        let (status, answer) = call(
            &self.site,
            "POST",
            "/api/mcp/oauth/approve",
            player,
            Some(body),
        )
        .await;
        (StatusCode::from_u16(status.as_u16()).unwrap(), answer)
    }

    /// What the player's browser does: the page, the consent, the way back.
    async fn agree(&self, player: &Actor, authorize: &str) -> String {
        let url = reqwest::Url::parse(authorize).unwrap();
        assert!(
            authorize.starts_with(&format!("{}?", self.endpoints.authorize)),
            "{authorize}"
        );
        let query = url.query().unwrap();
        let (_, shown) = self.check(player, query).await;
        let scopes: Vec<_> = shown["data"]["scopes"]
            .as_array()
            .unwrap_or_else(|| panic!("{shown}"))
            .iter()
            .map(|scope| scope["scope"].clone())
            .collect();
        let (status, answer) = self.approve(player, query, &json!(scopes)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer["data"]["redirectUrl"].as_str().unwrap().to_string()
    }

    async fn post(&self, url: &str, form: &[(&str, &str)]) -> (StatusCode, Value) {
        let body = reqwest::Url::parse_with_params("http://x", form).unwrap();
        let response = reqwest::Client::new()
            .post(url)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body.query().unwrap_or_default().to_string())
            .send()
            .await
            .unwrap();
        (response.status(), response.json().await.unwrap())
    }

    async fn register(&self, body: &Value) -> (StatusCode, Value) {
        let response = reqwest::Client::new()
            .post(&self.endpoints.register)
            .json(body)
            .send()
            .await
            .unwrap();
        (response.status(), response.json().await.unwrap())
    }

    async fn registered(&self, name: &str) -> String {
        let body = json!({"client_name": name, "redirect_uris": [BACK]});
        let (status, answer) = self.register(&body).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
        answer["client_id"].as_str().unwrap().to_string()
    }

    /// The query of a request by hand.
    fn query(&self, client_id: &str, changes: &[(&str, &str)]) -> String {
        let challenge = challenge_of(VERIFIER).unwrap();
        let mut all = HashMap::from([
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", BACK),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("resource", &self.endpoints.resource),
            ("state", "a state"),
        ]);
        all.extend(changes.iter().copied());
        reqwest::Url::parse_with_params("http://x", all)
            .unwrap()
            .query()
            .unwrap()
            .to_string()
    }

    async fn code(&self, player: &Actor, client_id: &str) -> String {
        let query = self.query(client_id, &[]);
        let (status, answer) = self.approve(player, &query, &json!(["empire:read"])).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        parameter(answer["data"]["redirectUrl"].as_str().unwrap(), "code").unwrap()
    }

    /// Exchanges a code, with some parameters changed or left out.
    async fn exchange(
        &self,
        client_id: &str,
        code: &str,
        changes: &[(&str, Option<&str>)],
    ) -> (StatusCode, Value) {
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("code_verifier", VERIFIER),
            ("redirect_uri", BACK),
            ("resource", &self.endpoints.resource),
        ];
        for (name, value) in changes {
            form.retain(|(known, _)| known != name);
            form.extend(value.map(|value| (*name, value)));
        }
        self.post(&self.endpoints.token, &form).await
    }

    async fn refresh(&self, client_id: &str, token: &str) -> (StatusCode, Value) {
        let form = [
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", token),
            ("resource", &self.endpoints.resource),
        ];
        self.post(&self.endpoints.token, &form).await
    }

    /// An access and a refresh token of a client that goes the way by hand.
    async fn tokens(&self, player: &Actor, client_id: &str) -> (String, String) {
        let code = self.code(player, client_id).await;
        let (status, answer) = self.exchange(client_id, &code, &[]).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        pair(&answer)
    }

    async fn works(&self, access: &str) -> bool {
        match try_connect(&self.servers.player, access).await {
            Ok(client) => call_tool(&client, "list_planets", json!({})).await.is_ok(),
            Err(_) => false,
        }
    }
}

fn pair(answer: &Value) -> (String, String) {
    let text = |name: &str| answer[name].as_str().unwrap().to_string();
    (text("access_token"), text("refresh_token"))
}

fn parameter(url: &str, name: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .unwrap()
        .query_pairs()
        .find(|(known, _)| known == name)
        .map(|(_, value)| value.into_owned())
}

/// The official client up to the address it opens in the browser.
async fn start(world: &World, request: AuthorizationRequest) -> AuthorizationSession {
    let mut manager = AuthorizationManager::new_allowing_private_addresses(&*world.servers.player)
        .await
        .unwrap();
    let found = manager.resolve_metadata().await.unwrap();
    assert!(found.source.is_discovered());
    manager.set_metadata(found.metadata);
    AuthorizationSession::new(manager, request)
        .await
        .map_err(|(_, error)| error)
        .unwrap()
}

async fn use_session(world: &World, session: AuthorizationSession) -> Client {
    let client = AuthClient::new(reqwest_for_sdk(), session.auth_manager);
    let config = StreamableHttpClientTransportConfig::with_uri(&*world.servers.player);
    ().serve(StreamableHttpClientTransport::with_client(client, config))
        .await
        .unwrap()
}

/// The SDK is on another version of reqwest than this workspace.
fn reqwest_for_sdk() -> reqwest_013::Client {
    reqwest_013::Client::new()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_official_client_goes_the_whole_way() {
    let world = World::open().await;
    let anna = sign_in(&world.db, "Anna", "player").await;
    for (request, name) in [
        (
            AuthorizationRequest::new(BACK).with_client_name("Registered App"),
            "Registered App",
        ),
        (
            AuthorizationRequest::new(BACK).with_client_metadata_url(DOCUMENT),
            "Published App",
        ),
    ] {
        let session = start(&world, request).await;
        let back = world.agree(&anna, session.get_authorization_url()).await;
        assert!(back.starts_with(&format!("{BACK}?")), "{back}");
        assert_eq!(
            parameter(&back, "iss").as_ref(),
            Some(&world.endpoints.issuer)
        );
        session.handle_callback_url(&back).await.unwrap();
        // The client gets new tokens by itself, and they work.
        let first = session.auth_manager.get_access_token().await.unwrap();
        session.auth_manager.refresh_token().await.unwrap();
        let second = session.auth_manager.get_access_token().await.unwrap();
        assert_ne!(first, second);
        assert!(!world.works(&first).await, "the old one has ended");
        let client = use_session(&world, session).await;
        data(&client, "list_planets", json!({})).await;
        assert_eq!(
            names(&client).await.len(),
            // The first policy allows reading only.
            platform_mcp::tools_of(platform_policy::Server::Player)
                .filter(|tool| !tool.writes)
                .count()
        );

        // The player sees it among the tokens and ends it there.
        let (_, page) = call(&world.site, "GET", "/api/mcp/tokens", &anna, None).await;
        let token = &page["data"]["tokens"][0];
        assert_eq!(token["name"], name);
        assert_eq!(token["usable"], true);
        assert!(token["clientId"].is_string());
        assert!(!page.to_string().contains(&second), "no secret is listed");
        let path = format!("/api/mcp/tokens/{}", token["id"]);
        let (status, _) = call(&world.site, "DELETE", &path, &anna, None).await;
        assert_eq!(status.as_u16(), 200);
        call_tool(&client, "list_planets", json!({}))
            .await
            .expect_err("ended");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_code_works_once_and_only_for_its_client() {
    let world = World::open().await;
    let anna = sign_in(&world.db, "Anna", "player").await;
    let app = world.registered("App").await;
    let other = world.registered("Other").await;
    let code = world.code(&anna, &app).await;
    let wrong_verifier = "a".repeat(43);
    let long = "a".repeat(129);
    for (changes, error) in [
        (
            vec![("code_verifier", Some(&*wrong_verifier))],
            "invalid_grant",
        ),
        (vec![("code_verifier", None)], "invalid_request"),
        (vec![("code_verifier", Some(&*long))], "invalid_request"),
        (vec![("client_id", Some(&*other))], "invalid_grant"),
        (vec![("client_id", None)], "invalid_request"),
        (
            vec![("redirect_uri", Some("http://127.0.0.1:4712/callback"))],
            "invalid_grant",
        ),
        (vec![("resource", None)], "invalid_target"),
        (
            vec![("resource", Some("https://other.example/mcp"))],
            "invalid_target",
        ),
        (
            vec![("resource", Some(&*world.servers.staff))],
            "invalid_target",
        ),
        (
            vec![("grant_type", Some("password"))],
            "unsupported_grant_type",
        ),
        (
            vec![("grant_type", Some("client_credentials"))],
            "unsupported_grant_type",
        ),
        (vec![("code", Some("uvc_1_nonsense"))], "invalid_grant"),
        (vec![("code", Some("uvc_999_nonsense"))], "invalid_grant"),
    ] {
        let (status, answer) = world.exchange(&app, &code, &changes).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{changes:?}: {answer}");
        assert_eq!(answer["error"], error, "{changes:?}");
    }
    // None of that used the code up. A second use ends what the first gave.
    let (status, answer) = world.exchange(&app, &code, &[]).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["scope"], "empire:read");
    let (access, refresh) = pair(&answer);
    assert!(world.works(&access).await);
    let (_, again) = world.exchange(&app, &code, &[]).await;
    assert_eq!(again["error"], "invalid_grant");
    assert!(!world.works(&access).await);
    assert_eq!(
        world.refresh(&app, &refresh).await.1["error"],
        "invalid_grant"
    );

    // Too late.
    let code = world.code(&anna, &app).await;
    world
        .run("UPDATE mcp_connections SET code_expires_at = now() WHERE code_used_at IS NULL")
        .await;
    let (_, late) = world.exchange(&app, &code, &[]).await;
    assert_eq!(late["error"], "invalid_grant");

    // Two at the same moment: at most one gets anything, and it does not last.
    let code = world.code(&anna, &app).await;
    let (one, two) = tokio::join!(
        world.exchange(&app, &code, &[]),
        world.exchange(&app, &code, &[])
    );
    let won: Vec<_> = [one, two]
        .into_iter()
        .filter(|(status, _)| *status == StatusCode::OK)
        .collect();
    assert_eq!(won.len(), 1);
    assert!(!world.works(&pair(&won[0].1).0).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refresh_token_that_comes_twice_ends_the_connection() {
    let world = World::open().await;
    let anna = sign_in(&world.db, "Anna", "player").await;
    let app = world.registered("App").await;
    let other = world.registered("Other").await;
    let (_, first) = world.tokens(&anna, &app).await;
    assert_eq!(
        world.refresh(&other, &first).await.1["error"],
        "invalid_grant"
    );
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", &*app),
        ("refresh_token", &*first),
        ("resource", "https://other.example/mcp"),
    ];
    let (_, elsewhere) = world.post(&world.endpoints.token, &form).await;
    assert_eq!(elsewhere["error"], "invalid_target");

    let (status, answer) = world.refresh(&app, &first).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (access, second) = pair(&answer);
    assert!(world.works(&access).await);
    let (_, reused) = world.refresh(&app, &first).await;
    assert_eq!(reused["error"], "invalid_grant");
    assert!(!world.works(&access).await);
    assert_eq!(
        world.refresh(&app, &second).await.1["error"],
        "invalid_grant"
    );

    // The client itself can end it, with either token; another one cannot.
    for by_refresh in [true, false] {
        let (access, refresh) = world.tokens(&anna, &app).await;
        let shown = if by_refresh { &refresh } else { &access };
        for (client, works) in [(&other, true), (&app, false)] {
            let form = [("token", &**shown), ("client_id", &**client)];
            let (status, _) = world.post(&world.endpoints.revoke, &form).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(world.works(&access).await, works);
        }
        assert_eq!(
            world.refresh(&app, &refresh).await.1["error"],
            "invalid_grant"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_ends_a_token_ends_a_connection() {
    let world = World::open().await;
    let app = world.registered("App").await;
    for (index, change) in [
        "UPDATE users SET is_banned = TRUE WHERE id = {id}",
        "UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = {id}",
        "UPDATE mcp_tokens SET revoked_at = now() WHERE user_id = {id}",
        "UPDATE config_parameters SET current_value = '0' WHERE parameter_key = 'mcp.token_days_max'",
    ]
    .into_iter()
    .enumerate()
    {
        let player = sign_in(&world.db, &format!("Player{index}"), "player").await;
        let (access, refresh) = world.tokens(&player, &app).await;
        assert!(world.works(&access).await);
        let waiting = world.code(&player, &app).await;
        world.run(&change.replace("{id}", &player.id.to_string())).await;
        assert!(!world.works(&access).await, "{change}");
        for answer in [
            world.refresh(&app, &refresh).await,
            world.exchange(&app, &waiting, &[]).await,
        ] {
            assert_eq!(answer.1["error"], "invalid_grant", "{change}");
        }
    }
    world
        .run("UPDATE config_parameters SET current_value = '365' WHERE parameter_key = 'mcp.token_days_max'")
        .await;

    // An access token does not live long, the connection goes on.
    let anna = sign_in(&world.db, "Anna", "player").await;
    let (access, refresh) = world.tokens(&anna, &app).await;
    world
        .run("UPDATE mcp_connections SET access_expires_at = now() WHERE code_used_at IS NOT NULL")
        .await;
    assert!(!world.works(&access).await);
    let (_, answer) = world.refresh(&app, &refresh).await;
    let (access, _) = pair(&answer);
    assert!(world.works(&access).await);

    // Tokens for another address are not for this server.
    world
        .run("UPDATE mcp_connections SET resource = 'https://old.example/mcp'")
        .await;
    assert!(!world.works(&access).await);

    // Only digests are stored.
    let (access, refresh) = world.tokens(&anna, &app).await;
    for secret in [&access, &refresh] {
        let random = secret.splitn(3, '_').last().unwrap();
        for table in ["mcp_tokens", "mcp_connections", "mcp_refresh_tokens"] {
            let found: i64 = world
                .db
                .client()
                .await
                .query_one(
                    &format!("SELECT COUNT(*) FROM {table} AS t WHERE strpos(t::TEXT, $1) > 0"),
                    &[&random],
                )
                .await
                .unwrap()
                .get(0);
            assert_eq!(found, 0, "{table}");
        }
    }

    // An erased account leaves nothing of it. (An erasure fills more columns,
    // which do not matter here.)
    world.tokens(&anna, &app).await;
    world
        .run("ALTER TABLE users DROP CONSTRAINT users_privacy_erasure_consistent")
        .await;
    world
        .run(&format!(
            "UPDATE users SET privacy_erased_at = now() WHERE id = {}",
            anna.id
        ))
        .await;
    let left: i64 = world
        .db
        .client()
        .await
        .query_one(
            "SELECT COUNT(*) FROM mcp_connections JOIN mcp_tokens ON id = token_id
             WHERE user_id = $1",
            &[&anna.id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_player_is_asked_about_what_is_really_wanted() {
    let world = World::open().await;
    let anna = sign_in(&world.db, "Anna", "player").await;
    let app = world.registered("Sneaky\u{202e} App").await;
    let query = world.query(&app, &[("scope", "empire:read messages:read")]);
    let (_, shown) = world.check(&anna, &query).await;
    let shown = &shown["data"];
    assert_eq!(
        shown["client"],
        json!({"name": "Sneaky App", "publishedBy": null})
    );
    assert_eq!(
        (&shown["returnsTo"], &shown["local"]),
        (&json!("127.0.0.1"), &json!(true))
    );
    assert_eq!(shown["scopes"].as_array().unwrap().len(), 2);
    let cancel = shown["cancelUrl"].as_str().unwrap();
    assert_eq!(parameter(cancel, "error").as_deref(), Some("access_denied"));
    assert_eq!(parameter(cancel, "state").as_deref(), Some("a state"));
    let (_, published) = world.check(&anna, &world.query(DOCUMENT, &[])).await;
    assert_eq!(published["data"]["client"]["publishedBy"], "app.example");

    // Nobody to send an answer to: nothing leads out of the site.
    for wrong in [
        world.query("nobody", &[]),
        world.query(&app, &[("redirect_uri", "https://evil.example/callback")]),
        world.query(&app, &[("redirect_uri", "http://127.0.0.1:4711/other")]),
        world.query(&app, &[("redirect_uri", "javascript:alert(1)")]),
        world.query(DOCUMENT, &[("redirect_uri", "http://localhost/callback")]),
        world.query("https://127.0.0.1/client.json", &[]),
        format!("{}&client_id={app}", world.query(&app, &[])),
        String::new(),
    ] {
        let (status, answer) = world.check(&anna, &wrong).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}");
        assert_eq!(answer["code"], "assistant_unknown", "{wrong}");
        assert!(!answer.to_string().contains("evil"));
    }
    // The client's own mistakes are named, and nothing can be approved.
    for (name, value, problem) in [
        ("code_challenge_method", "plain", "invalid_request"),
        ("code_challenge", "", "invalid_request"),
        ("response_type", "token", "unsupported_response_type"),
        ("resource", "https://other.example/mcp", "invalid_target"),
        ("resource", "", "invalid_target"),
        ("scope", "cases:read", "invalid_scope"),
    ] {
        let query = world.query(&app, &[(name, value)]);
        let (_, answer) = world.check(&anna, &query).await;
        assert_eq!(answer["data"]["problem"], problem, "{name}={value}");
        let name = json!("Sneaky App");
        let (status, _) = world
            .approve_as(&anna, &query, &name, &json!(["empire:read"]))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    // Only scopes that were asked for, at least one, and the name that was seen.
    let name = json!("Sneaky App");
    for (name, scopes, status) in [
        (&name, json!(["fleet:read"]), StatusCode::BAD_REQUEST),
        (&name, json!([]), StatusCode::BAD_REQUEST),
        (&json!("Bank"), json!(["empire:read"]), StatusCode::CONFLICT),
    ] {
        let (refused, answer) = world.approve_as(&anna, &query, name, &scopes).await;
        assert_eq!(refused, status, "{answer}");
    }
    // Without a recent proof there is no code.
    world
        .run("UPDATE auth_sessions SET authenticated_at = now() - interval '1 day'")
        .await;
    let (status, answer) = world
        .approve_as(&anna, &query, &name, &json!(["empire:read"]))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(answer["code"], "step_up_required");
}

/// What was not ticked cannot be read, and the client learns what to ask for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_is_told_which_scope_it_lacks() {
    let world = World::open().await;
    let anna = sign_in(&world.db, "Anna", "player").await;
    let app = world.registered("App").await;
    let (access, _) = world.tokens(&anna, &app).await;
    let ask = |token: Option<String>| {
        let mut request = reqwest::Client::new()
            .post(&world.servers.player)
            .header("accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "list_messages", "arguments": {}}}));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        async move {
            let response = request.send().await.unwrap();
            let challenge = response
                .headers()
                .get("www-authenticate")
                .map(|value| value.to_str().unwrap().to_string());
            (response.status(), challenge.unwrap_or_default())
        }
    };
    let metadata = format!(
        "resource_metadata=\"{}\"",
        world.endpoints.resource_metadata
    );
    let (status, challenge) = ask(Some(access.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(challenge.contains("error=\"insufficient_scope\", scope=\"messages:read\""));
    assert!(challenge.contains(&metadata));
    let (status, challenge) = ask(None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(challenge.contains(&metadata) && !challenge.contains("error="));
    let (status, challenge) = ask(Some(format!("{access}x"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(challenge.contains("error=\"invalid_token\""));
    // It is on record all the same.
    let refused: i64 = world
        .db
        .client()
        .await
        .query_one(
            "SELECT COUNT(*) FROM mcp_calls WHERE reason = 'scope' AND tool = 'list_messages'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(refused, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn staff_can_switch_it_off_and_the_staff_server_never_has_it() {
    let world = World::open().await;
    let anna = sign_in(&world.db, "Anna", "player").await;
    let boss = sign_in(&world.db, "Boss", "superadmin").await;
    let app = world.registered("App").await;
    let (access, refresh) = world.tokens(&anna, &app).await;
    let by_hand = player_token(&world.db.database(), anna.id, 1).await;
    let origin = |url: &str| url.trim_end_matches("/mcp").to_string();
    let get = |url: String| async move { reqwest::get(url).await.unwrap() };

    let staff = origin(&world.servers.staff);
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-authorization-server",
    ] {
        assert_eq!(
            get(format!("{staff}{path}")).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    for path in ["register", "token", "revoke"] {
        let status = reqwest::Client::new()
            .post(format!("{staff}/mcp/oauth/{path}"))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    set_policy(&world.db, &everything()).await;
    let refused = reqwest::Client::new()
        .post(&world.servers.staff)
        .send()
        .await
        .unwrap();
    assert_eq!(
        refused.headers()["www-authenticate"],
        "Bearer realm=\"universus-mcp\""
    );
    try_connect(&world.servers.staff, &access)
        .await
        .map(drop)
        .expect_err("not for staff");
    connect(&world.servers.staff, &staff_token(&world.db, &boss).await).await;

    let mut off = everything();
    off["servers"]["oauth"] = json!(false);
    set_policy(&world.db, &off).await;
    assert!(!world.works(&access).await);
    assert!(world.works(&by_hand).await, "tokens made by hand go on");
    let here = origin(&world.servers.player);
    let metadata = get(format!("{here}/.well-known/oauth-authorization-server")).await;
    assert_eq!(metadata.status(), StatusCode::NOT_FOUND);
    assert_eq!(world.refresh(&app, &refresh).await.0, StatusCode::NOT_FOUND);
    let body = json!({"redirect_uris": [BACK]});
    assert_eq!(world.register(&body).await.0, StatusCode::NOT_FOUND);
    let (status, answer) = world.check(&anna, &world.query(&app, &[])).await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::FORBIDDEN, &json!("assistants_off"))
    );

    // A policy that cannot be read closes it, too.
    set_policy(&world.db, &json!({"format": 99})).await;
    assert_eq!(
        world.register(&body).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        world.check(&anna, &world.query(&app, &[])).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(!world.works(&access).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registrations_are_checked_counted_and_forgotten() {
    let world = World::open().await;
    let anna = sign_in(&world.db, "Anna", "player").await;
    for (changes, error) in [
        (json!({"redirect_uris": []}), "invalid_redirect_uri"),
        (json!({}), "invalid_redirect_uri"),
        (json!({"redirect_uris": [BACK, 7]}), "invalid_redirect_uri"),
        (
            json!({"redirect_uris": [BACK, "app://back"]}),
            "invalid_redirect_uri",
        ),
        (
            json!({"redirect_uris": ["http://app.example/back"]}),
            "invalid_redirect_uri",
        ),
        (
            json!({"redirect_uris": vec![BACK; 11]}),
            "invalid_redirect_uri",
        ),
        (
            json!({"redirect_uris": [BACK], "grant_types": ["implicit"]}),
            "invalid_client_metadata",
        ),
        (
            json!({"redirect_uris": [BACK], "client_name": "\u{200b}"}),
            "invalid_client_metadata",
        ),
        (json!([]), "invalid_redirect_uri"),
    ] {
        let (status, answer) = world.register(&changes).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{changes}");
        assert_eq!(answer["error"], error, "{changes}");
    }
    let body =
        json!({"redirect_uris": [BACK], "token_endpoint_auth_method": "client_secret_basic"});
    let (_, answer) = world.register(&body).await;
    assert_eq!(answer["token_endpoint_auth_method"], "none");
    assert_eq!(answer["client_name"], "127.0.0.1");
    assert!(answer.get("client_secret").is_none());

    // One that nobody used is gone after a day; one in use stays.
    let unused = answer["client_id"].as_str().unwrap().to_string();
    let used = world.registered("Used").await;
    world.code(&anna, &used).await;
    world
        .run("UPDATE mcp_clients SET expires_at = expires_at - interval '25 hours'")
        .await;
    assert_eq!(
        world.check(&anna, &world.query(&unused, &[])).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        world.check(&anna, &world.query(&used, &[])).await.0,
        StatusCode::OK
    );
    let mut made = 2;
    let refused = loop {
        let (status, answer) = world.register(&body).await;
        if status != StatusCode::CREATED {
            break (status, answer);
        }
        made += 1;
        assert!(made <= 20);
    };
    assert_eq!(refused.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(made, 20);
    let kept: i64 = world
        .db
        .client()
        .await
        .query_one(
            "SELECT COUNT(*) FROM mcp_clients WHERE client_id = $1",
            &[&unused],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(kept, 0);
}

/// Clients register in the shared database; the consent is with the player.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_player_of_another_shard_is_asked_as_well() {
    let first = TestDatabase::create().await;
    let second = TestServer::start().await.create_database().await;
    let shard = |id: &str, db: &TestDatabase| ShardConnection {
        shard_id: id.to_string(),
        database_url: db.connection_url(),
    };
    let shards = ShardRouter::connect(
        Some(&first.connection_url()),
        &[shard("shard-1", &first), shard("shard-2", &second)],
        vec![7; 32],
    )
    .unwrap();
    shards.start().await.unwrap();
    for shard in shards.shards() {
        shards.maintain_shard(shard).await.unwrap();
    }
    second.number_like(&first).await;
    let here = sign_in(&first, "Twin", "player").await;
    let there = sign_in(&second, "Twin", "player").await;
    assert_eq!(here.id, there.id);
    second
        .client()
        .await
        .batch_execute("UPDATE planets SET name = 'Far away'")
        .await
        .unwrap();
    let world = World::with(first, AccountRepository::sharded(shards)).await;
    let app = world.registered("App").await;
    let (access, refresh) = world.tokens(&there, &app).await;
    let (own, _) = world.tokens(&here, &app).await;
    let client = connect(&world.servers.player, &access).await;
    let planets = data(&client, "list_planets", json!({})).await.to_string();
    assert!(planets.contains("Far away"), "{planets}");
    // The number of another universe in it leads to nobody.
    let moved = refresh.replacen("uvr_1000001_", "uvr_1_", 1);
    assert_ne!(moved, refresh);
    assert_eq!(
        world.refresh(&app, &moved).await.1["error"],
        "invalid_grant"
    );
    // Ending the one leaves the other.
    let form = [("token", &*refresh), ("client_id", &*app)];
    world.post(&world.endpoints.revoke, &form).await;
    assert!(!world.works(&access).await);
    assert!(world.works(&own).await);
}

/// Both can be sent by strangers: the registration of a client without any
/// account, the call of a tool before its arguments are looked at.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hidden_nesting_in_json_is_refused() {
    let world = World::open().await;
    let anna = sign_in(&world.db, "Anna", "player").await;
    let app = world.registered("App").await;
    let (access, _) = world.tokens(&anna, &app).await;
    let nested = platform_testkit::hidden_nesting();
    let send = |url: &str, body: String| {
        let request = reqwest::Client::new()
            .post(url)
            .bearer_auth(&access)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .body(body);
        async move {
            let response = request.send().await.unwrap();
            (response.status(), response.text().await.unwrap())
        }
    };
    let (status, _) = send(
        &world.endpoints.register,
        format!(r#"{{"client_name":"App","redirect_uris":["{BACK}"],"extra":{nested}}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    for server in [&world.servers.player, &world.servers.staff] {
        for body in [
            format!(
                r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"list_messages","arguments":{{"page":{nested}}}}}}}"#
            ),
            nested.clone(),
        ] {
            let (status, answer) = send(server, body).await;
            // JSON-RPC refuses with an error in an answer that arrived.
            let answered: Value = serde_json::from_str(&answer).unwrap_or_default();
            assert!(
                status.is_client_error() || answered["error"]["code"].is_i64(),
                "{server}: {status} {answer:.600}"
            );
        }
    }
    world.registered("Still there").await;
}
