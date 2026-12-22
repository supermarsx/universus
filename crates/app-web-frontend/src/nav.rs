//! Navigation and the shell around signed-in pages.

use std::sync::Arc;

use app_admin_web::role_is_admin;
use axum::extract::{Extension, OriginalUri};
use axum::response::Html;
use axum::Json;
use platform_auth::Claims;
use serde::{Deserialize, Serialize};

use crate::client::CLIENT_JS;
use crate::pages::{self, page_body_for, AccessLevel};
use crate::styles::CSS;
use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NavigationItem {
    pub path: String,
    pub title: String,
    pub section: String,
    pub active: bool,
}

/// One link in the navigation.
struct NavEntry {
    path: String,
    title: &'static str,
    section: &'static str,
}

/// The links shown to a signed-in person, in display order.
fn nav_entries(admin_base_path: &str, is_admin: bool) -> Vec<NavEntry> {
    let mut entries: Vec<_> = pages::routes()
        .iter()
        // Skip .html duplicates in the nav list
        .filter(|entry| entry.access != AccessLevel::Public && !entry.path.ends_with(".html"))
        .map(|entry| NavEntry {
            path: entry.path.to_string(),
            title: entry.title,
            section: entry.nav_section.unwrap_or("general"),
        })
        .collect();
    if is_admin {
        entries.extend(
            app_admin_web::nav_links(admin_base_path).map(|(path, title)| NavEntry {
                path,
                title,
                section: app_admin_web::NAV_SECTION,
            }),
        );
    }
    entries
}

pub(crate) async fn navigation_handler(
    Extension(state): Extension<Arc<AppState>>,
    uri: OriginalUri,
    claims: Option<Extension<Claims>>,
) -> Json<Vec<NavigationItem>> {
    let current_path = uri.path().to_string();
    let is_admin = claims
        .as_ref()
        .map(|claims| role_is_admin(&claims.0.role))
        .unwrap_or(false);

    let items = nav_entries(&state.admin_base_path, is_admin)
        .into_iter()
        .map(|entry| NavigationItem {
            active: current_path == entry.path,
            path: entry.path,
            title: entry.title.to_string(),
            section: entry.section.to_string(),
        })
        .collect();
    Json(items)
}

pub(crate) async fn template_page(
    title: &'static str,
    section: &'static str,
    Extension(state): Extension<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
    claims: Option<Extension<Claims>>,
) -> Html<String> {
    let route_path = uri.path();
    let username = claims
        .as_ref()
        .map(|c| c.0.username.as_str())
        .unwrap_or("Guest");
    let role = claims
        .as_ref()
        .map(|c| c.0.role.as_str())
        .unwrap_or("anonymous");

    Html(render_shell(
        &state.admin_base_path,
        title,
        section,
        route_path,
        username,
        role,
        &page_body_for(title),
    ))
}

/// The document around every signed-in page, admin pages included.
pub(crate) fn render_shell(
    admin_base_path: &str,
    title: &str,
    section: &str,
    route_path: &str,
    username: &str,
    role: &str,
    body: &str,
) -> String {
    let nav_html = build_nav_html(admin_base_path, route_path, role);

    format!(
        r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <meta name="route-title" content="{title}">
  <meta name="route-path" content="{route_path}">
  <meta name="nav-section" content="{section}">
  <meta name="api-prefix" content="/game-api">
  <title>{title} - Universus</title>
  <style>{CSS}</style>
</head>
<body data-page="{title}">
  <a class="skip-link" href="#content">Skip to content</a>
  <header>
    <div class="header-brand"><a href="/overview">Universus</a></div>
    <div class="header-user">
      <span class="username">{username}</span>
      <span class="role">[{role}]</span>
      <a href="/account/settings">Settings</a>
      <a href="/login" id="logout-link">Logout</a>
    </div>
  </header>
  <div class="layout">
    <nav>{nav_html}</nav>
    <main>
      <h1>{title}</h1>
      <div id="content" data-route="{route_path}">
        {body}
      </div>
    </main>
  </div>
  <footer>Universus &copy; 2026</footer>
  <script>{client_js}</script>
</body>
</html>"##,
        title = title,
        route_path = route_path,
        section = section,
        username = username,
        role = role,
        nav_html = nav_html,
        body = body,
        client_js = CLIENT_JS.as_str(),
    )
}

fn build_nav_html(admin_base_path: &str, current_path: &str, role: &str) -> String {
    let is_admin = role_is_admin(role);

    // Group routes by section.
    let entries = nav_entries(admin_base_path, is_admin);
    let mut sections: Vec<(&str, Vec<(&str, &str)>)> = Vec::new();
    let section_order = ["game", "alliance", "social", "shop", "account", "admin"];

    for section_name in &section_order {
        let mut items = Vec::new();
        for entry in &entries {
            if entry.section != *section_name {
                continue;
            }
            items.push((entry.path.as_str(), entry.title));
        }
        if !items.is_empty() {
            sections.push((section_name, items));
        }
    }

    let mut html = String::from("<ul>");
    for (section_name, items) in &sections {
        html.push_str(&format!(
            "<li class=\"nav-section\">{}</li>",
            capitalize(section_name)
        ));
        for (path, title) in items {
            let active = if *path == current_path { " active" } else { "" };
            html.push_str(&format!(
                "<li><a href=\"{path}\" class=\"nav-link{active}\">{title}</a></li>"
            ));
        }
    }
    html.push_str("</ul>");
    html
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(c) => c.to_uppercase().to_string() + chars.as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn nav_api_requires_auth() {
        let app = test_router();
        let resp = app
            .oneshot(Request::get("/api/nav").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn nav_api_returns_items_for_user() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/api/nav")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let items: Vec<NavigationItem> = serde_json::from_slice(&body).unwrap();
        assert!(!items.is_empty());
        // Normal user should NOT see admin items
        assert!(items.iter().all(|i| i.section != "admin"));
        // Should see game items
        assert!(items.iter().any(|i| i.section == "game"));
    }

    #[tokio::test]
    async fn nav_api_shows_admin_items_for_admin() {
        let app = test_router();
        let token = admin_token();
        let resp = app
            .oneshot(
                Request::get("/api/nav")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let items: Vec<NavigationItem> = serde_json::from_slice(&body).unwrap();
        assert!(items.iter().any(|i| i.section == "admin"));
    }

    #[tokio::test]
    async fn authenticated_page_has_nav_and_header() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/messages")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        // Has proper structure
        assert!(html.contains("<header>"));
        assert!(html.contains("<nav>"));
        assert!(html.contains("<main>"));
        assert!(html.contains("<footer>"));
        // Has navigation links
        assert!(html.contains("nav-link"));
        // Has user info
        assert!(html.contains("player1"));
        // Has page-specific content
        assert!(html.contains("message-folders"));
    }

    #[tokio::test]
    async fn html_page_has_correct_meta_tags() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/research")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("route-title"));
        assert!(html.contains("route-path"));
        assert!(html.contains("nav-section"));
        assert!(html.contains("<title>Research - Universus</title>"));
    }

    #[test]
    fn capitalize_works() {
        assert_eq!(capitalize("game"), "Game");
        assert_eq!(capitalize("admin"), "Admin");
        assert_eq!(capitalize(""), "");
    }

    #[test]
    fn navigation_item_serializes() {
        let item = NavigationItem {
            path: "/overview".to_string(),
            title: "Overview".to_string(),
            section: "game".to_string(),
            active: true,
        };
        let json = serde_json::to_string(&item).unwrap();
        assert!(json.contains("\"active\":true"));
    }

    #[test]
    fn build_nav_html_for_user() {
        let nav = build_nav_html("/admin", "/overview", "user");
        assert!(nav.contains("Overview"));
        assert!(nav.contains("Buildings"));
        // Should NOT contain admin links
        assert!(!nav.contains("Admin Dashboard"));
    }

    #[test]
    fn build_nav_html_for_admin() {
        let nav = build_nav_html("/admin", "/admin/dashboard", "admin");
        assert!(nav.contains("Admin Dashboard"));
        assert!(nav.contains("Overview"));
    }
}
