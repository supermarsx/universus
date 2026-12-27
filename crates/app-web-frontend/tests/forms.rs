//! What people type while the script of a page is late or missing. Both sites
//! run on one port in front of an API that knows only what the pages between a
//! visitor and the admin site ask for. The browser part is
//! `tests/forms/browser.mjs`.

use std::net::{SocketAddr, TcpListener};
use std::path::Path;

use app_admin_web::{AdminSiteConfig, SiteUrl};
use app_web_frontend::{build_router_with_state, AppState};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use platform_auth::{AuthConfig, TrustedProxies, STAFF_COOKIE};
use serde_json::{json, Value};

const SLUG: &str = "abcdefghijklmnopqrstuvwxyz234567";
/// Of a link in an email.
const TOKEN: &str = "#token=abcdefghijklmnopqrstuvwxyz";

/// The name in the token of a session is the step that it still needs.
async fn session(headers: HeaderMap) -> (StatusCode, Json<Value>) {
    let token = headers["authorization"].to_str().unwrap();
    let claims =
        platform_auth::validate_token(&AuthConfig::default(), &token["Bearer ".len()..]).unwrap();
    let state = json!({"status": "ok", "data": {
        "open": false, "nextStep": claims.username, "roles": [], "permissions": [],
    }});
    (StatusCode::OK, Json(state))
}

async fn site_address() -> Json<Value> {
    let digest: String = platform_auth::site_slug_digest(SLUG)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Json(json!({"status": "ok", "data": {"digest": digest}}))
}

fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (listener, url)
}

fn serve(listener: TcpListener, router: Router) {
    let server = axum::Server::from_tcp(listener)
        .unwrap()
        .serve(router.into_make_service_with_connect_info::<SocketAddr>());
    tokio::spawn(async move { server.await.unwrap() });
}

fn page(name: &str, path: &str, forms: u8) -> Value {
    json!({"name": name, "path": path, "forms": forms})
}

/// A page of somebody whose session still needs this step.
fn between(name: &str, step: &str, forms: u8) -> Value {
    let token = platform_auth::generate_token(&AuthConfig::default(), "1", step, "user", None);
    let mut page = page(name, &format!("/{SLUG}"), forms);
    page["cookie"] =
        json!({"name": STAFF_COOKIE, "value": token.unwrap(), "path": format!("/{SLUG}")});
    page
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_typed_is_lost_or_in_an_address_while_the_script_is_missing() {
    let (api, api_url) = listen();
    let (site, site_url) = listen();
    serve(
        api,
        Router::new()
            .route("/api/admin/session", get(session))
            .route("/api/admin/site-address", get(site_address))
            .fallback(|| async {
                let answer = json!({"error": "not_here", "message": "Not in this test"});
                (StatusCode::NOT_FOUND, Json(answer))
            }),
    );
    let mut state = AppState::new(AuthConfig::default());
    state.api_gateway_url = api_url.clone();
    state.developer_pages = true;
    let own_url = SiteUrl::parse("SITE", &site_url).unwrap();
    state.admin_site = Some(AdminSiteConfig {
        shared_port: true,
        site_url: own_url,
        game_url: None,
        admin_api_url: api_url.clone(),
        gateway_url: api_url,
        auth: AuthConfig::default(),
        proxies: TrustedProxies::default(),
    });
    serve(site, build_router_with_state(state));

    let mut login = page("login", "/login", 1);
    login["sends"] = json!({"to": "/api/auth/login",
        "fields": {"email": "ada@example.test", "password": "Str0ng-Password"}});
    let mut forgot = page("forgotten password", "/forgot-password", 1);
    forgot["sends"] = json!({"to": "/api/auth/password/forgot",
        "fields": {"email": "ada@example.test"}});
    let mut reset = page("new password", &format!("/reset-password{TOKEN}"), 1);
    reset["sends"] = json!({"to": "/api/auth/password/reset",
        "fields": {"password": "Str0ng-Password", "password-confirm": "Str0ng-Password"}});
    let mut admin_login = page("admin sign-in", &format!("/{SLUG}"), 1);
    admin_login["sends"] = login["sends"].clone();
    let mut approve = between("admin approval", "activation_code_required", 1);
    approve["sends"] = json!({"to": "/api/admin/session/activation",
        "fields": {"activation": "abcdefgh"}});
    let step_up = json!({"to": "/api/auth/step-up",
        "fields": {"password": "Str0ng-Password", "code": "123456"}});
    let mut confirm = between("admin confirmation", "step_up_required", 1);
    confirm["sends"] = step_up.clone();
    let mut locked = between("admin lock", "admin_session_expired", 1);
    locked["sends"] = step_up;
    // The script says there that the sign-in has expired, instead of the form.
    let mut provider = page("sign-up after a provider", "/oauth/register", 1);
    provider["changes"] = json!(true);

    let setup = json!({"base": site_url, "pages": [
        login,
        page("sign-up", "/register", 1),
        provider,
        page("code after a provider", "/oauth/second-factor", 1),
        forgot,
        reset,
        page("confirm an address", &format!("/verify-email{TOKEN}"), 1),
        page("confirm a new address", &format!("/confirm-email{TOKEN}"), 1),
        page("undo a new address", &format!("/undo-email{TOKEN}"), 1),
        page("conditions", "/conditions", 2),
        page("staff view", "/staff-view", 1),
        admin_login,
        between("admin enrolment", "second_factor_enrolment_required", 2),
        approve,
        confirm,
        locked,
    ]});
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/forms/browser.mjs");
    let run = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .arg(script)
            .env("SETUP", setup.to_string())
            .output()
            .expect("this test needs Node.js")
    });
    let run = run.await.unwrap();
    let output = String::from_utf8_lossy(&run.stdout);
    println!("{output}{}", String::from_utf8_lossy(&run.stderr));
    assert!(run.status.success());
}
