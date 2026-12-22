//! Every page, route and script of the site, compared with a recording made
//! from the unsplit `lib.rs` and `ui.rs` (commit 8ec621b).
//!
//! Style sheet, script and navigation are recorded once and replaced by a
//! marker in each page, so nothing is left out of the comparison.
//!
//! The recording stays as it was made. The intended changes since are listed in
//! `INTENDED_SCRIPT_CHANGES`: the state shown when the API answers 501, a login
//! that no longer expects a token in the response body, the password an erasure
//! request needs, the present answers for diplomacy and for debris without a
//! planet, and the key that a private message needs.
//!
//! This test guards the split only. Once pages change on purpose, delete it
//! together with `tests/snapshots`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use app_web_frontend::{build_router_with_state, AppState};
use axum::body::Body;
use axum::http::Request;
use platform_auth::AuthConfig;
use tower::ServiceExt;

const PATHS: &[&str] = &[
    "/",
    "/index.html",
    "/login",
    "/register",
    "/forgot-password",
    "/overview",
    "/overview.html",
    "/buildings",
    "/buildings.html",
    "/research",
    "/research.html",
    "/shipyard",
    "/shipyard.html",
    "/fleet",
    "/fleet.html",
    "/galaxy",
    "/galaxy.html",
    "/leaderboard",
    "/leaderboard.html",
    "/messages",
    "/messages.html",
    "/shop",
    "/shop.html",
    "/notifications",
    "/notifications.html",
    "/matrix-shop",
    "/matrix-shop.html",
    "/chat",
    "/chat.html",
    "/account/settings",
    "/account/security",
    "/account/2fa",
    "/account/email",
    "/account/password",
    "/account/privacy",
    "/account/transfer",
    "/alliance",
    "/alliance/dashboard",
    "/alliance/wars",
    "/alliance/diplomacy",
    "/alliance/manage",
    "/admin",
    "/admin.html",
    "/admin/dashboard",
    "/admin/users",
    "/admin/monitoring",
    "/admin/settings",
    "/admin/events",
    "/admin/analytics",
    "/admin/audit",
    "/admin/sms-service",
    "/admin/bots",
    "/admin/bots.html",
    "/api/nav",
    "/health",
    "/404",
    "/does-not-exist",
    "/admin/",
    "/admin/does-not-exist",
    "/login.html",
    "/game-api/internal/config",
];

/// Paths whose handling of other methods is recorded as well.
const METHOD_PATHS: &[&str] = &[
    "/",
    "/login",
    "/overview",
    "/admin",
    "/admin/users",
    "/nope",
];

/// Text of the recorded script, and what replaces it.
const INTENDED_SCRIPT_CHANGES: &[(&str, &str)] = &[
    (
        "  async function api(path",
        "  const NOT_AVAILABLE = 'This feature is not available yet.';\n\n  async function api(path",
    ),
    (
        "new Error(payload?.error || `Request",
        "new Error(response.status === 501 ? NOT_AVAILABLE : payload?.error || `Request",
    ),
    (
        "    target.setAttribute('aria-busy', 'false');\n",
        r#"    target.setAttribute('aria-busy', 'false');
    if (error?.status === 501) {
      target.innerHTML = `<div class="empty-state" role="status">${escapeHtml(NOT_AVAILABLE)}</div>`;
      return;
    }
"#,
    ),
    (
        "if (!payload?.token) throw new Error('The gateway did not return a session token.');",
        "if (!payload?.sessionId) throw new Error('The gateway did not return a session id.');",
    ),
    (
        r#"<input name="confirmation" autocomplete="off" required></label><button type="submit" class="secondary">Request erasure</button>"#,
        r#"<input name="confirmation" autocomplete="off" required></label><label>Your password<input name="password" type="password" autocomplete="current-password" maxlength="1024" required></label><button type="submit" class="secondary">Request erasure</button>"#,
    ),
    (
        r#"...(confirmation ? { confirmation } : {}), ...(changes"#,
        r#"...(confirmation ? { confirmation } : {}), ...(requestType === 'erasure' ? { password: form.elements.password.value } : {}), ...(changes"#,
    ),
    (
        r#"${diplomacy.map((relation)"#,
        r#"${diplomacy.relations.map((relation)"#,
    ),
    (
        r#"relation.relation === 'ally' ? 'ally'"#,
        r#"relation.relation === 'pact' ? 'ally'"#,
    ),
    (
        r#"escapeHtml(slot.planetName || slot.occupant)"#,
        r#"escapeHtml(slot.planetName || slot.occupant || 'Debris field')"#,
    ),
    (
        r#"${view.slots.length} occupied"#,
        r#"${view.slots.filter((slot) => slot.planetName).length} occupied"#,
    ),
    (
        r#"    form.addEventListener('submit', async (event) => { event.preventDefault(); const data = Object.fromEntries(new FormData(form)); try { const result = await api('/api/messages/send', { method: 'POST', body: jsonBody(data) }); feedback(form, `Message queued as ${result.messageId}.`); form.reset(); } catch (error) { feedback(form, error.message, true); } });"#,
        r#"    // One key for one message, so that sending the same again after an error stores it once.
    let pending = null;
    form.addEventListener('submit', async (event) => { event.preventDefault(); const data = Object.fromEntries(new FormData(form)); const written = JSON.stringify(data); if (pending?.written !== written) pending = { written, commandId: globalThis.crypto?.randomUUID?.() || `message-${Date.now()}-${Math.random().toString(16).slice(2)}` }; try { await api('/api/messages/send', { method: 'POST', body: jsonBody({ ...data, commandId: pending.commandId }) }); pending = null; feedback(form, 'Message sent.'); form.reset(); } catch (error) { feedback(form, error.message, true); } });"#,
    ),
];

fn state() -> AppState {
    AppState::new(AuthConfig {
        jwt_secret: "snapshot-secret".to_string(),
        ..AuthConfig::default()
    })
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    let end = text[start..].rfind(close)? + start;
    Some(&text[start..end])
}

/// Records `value` under `name`, or checks that it equals the earlier record.
fn once(shared: &mut BTreeMap<String, String>, name: &str, value: &str, request: &str) {
    let known = shared
        .entry(name.to_string())
        .or_insert_with(|| value.to_string());
    assert_eq!(known, value, "{name} differs on {request}");
}

/// `script_growth` is how much longer the script became on purpose. It is taken
/// off each `content-length`, which was recorded with the original script.
async fn record(script_growth: usize) -> BTreeMap<String, String> {
    let app = build_router_with_state(state());
    let mut shared = BTreeMap::new();
    let mut pages = String::new();

    let mut requests: Vec<(&str, &str)> = PATHS.iter().map(|path| ("GET", *path)).collect();
    for path in METHOD_PATHS {
        requests.extend([("HEAD", *path), ("POST", *path)]);
    }

    for (method, path) in requests {
        for role in ["anonymous", "user", "moderator", "admin", "superadmin"] {
            let mut request = Request::builder().method(method).uri(path);
            if role != "anonymous" {
                let token = platform_auth::generate_token(
                    &state().auth_config,
                    "account-1",
                    "commander1",
                    role,
                    None,
                )
                .unwrap();
                request = request.header("cookie", format!("universus_token={token}"));
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();

            let request = format!("{method} {path} as {role}");
            let status = response.status();
            writeln!(pages, "=== {request}: {}", status.as_u16()).unwrap();
            let mut headers: Vec<_> = response
                .headers()
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_string()))
                .collect();
            let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
            let mut body = String::from_utf8(body.to_vec()).unwrap();
            // A HEAD answer has no body, but its length counts the script.
            let has_script = body.contains("<script>") || (method == "HEAD" && status.is_success());
            headers.sort();
            for (name, value) in &mut headers {
                if name == "content-length" && has_script {
                    *value = (value.parse::<usize>().unwrap() - script_growth).to_string();
                }
                writeln!(pages, "{name}: {value}").unwrap();
            }
            if let Some(css) = between(&body, "<style>", "</style>").map(str::to_string) {
                once(&mut shared, "site.css", &css, &request);
                body = body.replacen(&css, "{CSS}", 1);
            }
            if let Some(js) = between(&body, "<script>", "</script>").map(str::to_string) {
                once(&mut shared, "client.js", &js, &request);
                body = body.replacen(&js, "{JS}", 1);
            }
            if let Some(nav) = between(&body, "<nav>", "</nav>").map(str::to_string) {
                let active: Vec<_> = nav
                    .split("<li><a href=\"")
                    .filter(|link| link.contains("nav-link active"))
                    .filter_map(|link| link.split('"').next())
                    .collect();
                // Public pages show the guest navigation to everyone.
                let shown_role = between(&body, "<span class=\"role\">[", "]</span>").unwrap();
                let marker = format!("{{NAV {shown_role}, active: {}}}", active.join(" "));
                once(
                    &mut shared,
                    &format!("nav-{shown_role}.html"),
                    &nav.replace("nav-link active", "nav-link"),
                    &request,
                );
                body = body.replacen(nav.as_str(), &marker, 1);
            }
            writeln!(pages, "{body}").unwrap();
        }
    }
    shared.insert("pages.txt".to_string(), pages);
    shared
}

#[tokio::test]
async fn pages_routes_and_script_match_the_recording() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let script_growth = INTENDED_SCRIPT_CHANGES
        .iter()
        .map(|(old, new)| new.len() - old.len())
        .sum();
    let actual = record(script_growth).await;

    for (name, text) in &actual {
        let mut recorded = std::fs::read_to_string(directory.join(name))
            .unwrap_or_else(|error| panic!("read snapshot {name}: {error}"));
        if name == "client.js" {
            for (old, new) in INTENDED_SCRIPT_CHANGES {
                assert_eq!(recorded.matches(old).count(), 1, "{old}");
                recorded = recorded.replacen(old, new, 1);
            }
        }
        if let Some((line, (new, old))) = text
            .split('\n')
            .zip(recorded.split('\n'))
            .enumerate()
            .find(|(_, (new, old))| new != old)
        {
            panic!(
                "{name} line {}\n recorded: {old}\n rendered: {new}",
                line + 1
            );
        }
        assert_eq!(text.len(), recorded.len(), "{name} has another length");
    }
}
