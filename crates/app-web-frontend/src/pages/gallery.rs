//! Every shared component on one page, for the people who build pages.
//!
//! The page exists only where developer pages are on, needs no session and
//! asks the API nothing: `client/gallery.js` answers with samples. Its own
//! text is English on purpose; the components on it are translated.
//!
//! Building a page:
//! - Contents come from `body_for` as a template with `{{area.key}}` texts, or
//!   from a view that the area's script adds with `registerView`.
//! - Use the functions of `client/components.js` and the classes shown here.
//!   They escape what they are given. No `style` or `on...` attributes: the
//!   content policy blocks them.
//! - A live view rewrites its whole element when it is loaded again; the shell
//!   does so after an event and when another colony is chosen.

use std::sync::Arc;

use axum::extract::Extension;
use axum::response::Html;

use crate::i18n::Language;
use crate::layout::{escape, icon};
use crate::nav::Shell;
use crate::AppState;

pub(crate) const PATH: &str = "/dev/components";

pub(crate) async fn component_gallery(
    Extension(state): Extension<Arc<AppState>>,
    Language(locale): Language,
) -> Html<String> {
    Html(
        Shell {
            locale,
            developer: state.developer_pages,
            title: "Components",
            view: "Components",
            section: "game",
            path: PATH,
            username: "Commander",
            admin_links: None,
            body: &body(),
            sidebar: "",
            script: "gallery.js",
        }
        .render(),
    )
}

/// One sample with the markup or call that makes it.
fn sample(title: &str, code: &str, html: &str) -> String {
    format!(
        r#"<section class="panel sample"><h2>{title}</h2><div class="sample-view">{html}</div><pre tabindex="0" role="region" aria-label="Code: {title}"><code>{code}</code></pre></section>"#,
        title = escape(title),
        code = escape(code),
    )
}

/// A sample that `gallery.js` fills in by name.
fn scripted(title: &str, code: &str, name: &str) -> String {
    sample(title, code, &format!(r#"<div data-sample="{name}"></div>"#))
}

fn body() -> String {
    let fields = r#"<form class="auth-form" data-sample-form method="post" novalidate>
<div class="field"><label for="g-name">Colony name</label><input id="g-name" name="name" required minlength="3" aria-describedby="g-name-hint g-name-error"><p class="field-hint" id="g-name-hint">Other players see it.</p><p class="field-error" id="g-name-error" hidden></p></div>
<div class="field"><label for="g-ship">Ship</label><select id="g-ship" name="ship"><option>Small cargo</option><option>Cruiser</option></select></div>
<fieldset class="field-grid"><legend>Cargo</legend><div class="field"><label for="g-metal">Metal</label><input id="g-metal" type="number" min="0" value="0"></div><div class="field"><label for="g-crystal">Crystal</label><input id="g-crystal" type="number" min="0" value="0"></div><div class="field"><label for="g-deuterium">Deuterium</label><input id="g-deuterium" type="number" min="0" value="0"></div></fieldset>
<div class="button-row"><button type="submit" disabled data-held>Rename colony</button></div>
<p class="form-feedback" role="status" aria-live="polite"></p></form>"#;
    let tabs = r#"<div class="tabs" role="tablist" aria-label="Fleet" data-sample-tabs><button type="button" class="tab" role="tab" id="g-tab-1" aria-controls="g-panel-1" aria-selected="true">Under way</button><button type="button" class="tab" role="tab" id="g-tab-2" aria-controls="g-panel-2" aria-selected="false">In port</button></div><div role="tabpanel" id="g-panel-1" aria-labelledby="g-tab-1" tabindex="0"><p>Two fleets are flying.</p></div><div role="tabpanel" id="g-panel-2" aria-labelledby="g-tab-2" tabindex="0" hidden><p>Every other ship is at home.</p></div>"#;
    let icons: String = [
        "overview",
        "buildings",
        "research",
        "shipyard",
        "fleet",
        "galaxy",
        "ranking",
        "messages",
        "alerts",
        "chat",
        "shop",
        "matrix",
        "alliance",
        "war",
        "diplomacy",
        "manage",
        "transfer",
        "account",
        "lock",
        "privacy",
        "metal",
        "crystal",
        "deuterium",
        "energy",
        "darkMatter",
        "clock",
        "wait",
        "check",
        "warning",
        "info",
        "error",
        "refresh",
    ]
    .iter()
    .map(|name| format!(r#"<li>{}<small>{name}</small></li>"#, icon(name)))
    .collect();

    [
        r#"<div class="gallery">"#.to_string(),
        sample(
            "Buttons",
            r#"<button> <button class="secondary"> <button class="danger"> <button class="compact-button">"#,
            r#"<div class="button-row"><button type="button">Build</button><button type="button" class="secondary">Refresh</button><button type="button" class="danger">Abandon colony</button><button type="button" class="secondary compact-button">Cancel</button><button type="button" disabled>Build</button><button type="button" class="link-button">Show details</button></div>"#,
        ),
        scripted("Status chips", "statusChip(text, tone)", "chips"),
        scripted(
            "Tooltips",
            "<a${tipText(text)}> tipWord(html, tipCard({ title, icon, text, rows, note })) tipSign(label, tip) <button${refusal(reason)}>",
            "tooltips",
        ),
        scripted("Prices", "costList(cost, stock)", "cost"),
        scripted("Orders", "queueList(items); startCountdowns(root, onEnd)", "queue"),
        scripted("Table", "dataTable({ caption, columns, rows, empty })", "table"),
        scripted("Wide table", "dataTable({ ..., scroll: true })", "wide-table"),
        sample("Tabs", "wireTabs(list, onChange)", tabs),
        sample("Form", "validateForm(form); fieldError(input, message); withButtonLock(button, task)", fields),
        sample(
            "Notices",
            "notify({ tone, title, text, action })",
            r#"<div class="button-row"><button type="button" class="secondary" data-notify="info">Info</button><button type="button" class="secondary" data-notify="good">Good</button><button type="button" class="secondary" data-notify="warn">Warning</button><button type="button" class="secondary" data-notify="danger">Attack</button></div>"#,
        ),
        sample(
            "Question",
            "await confirmAction({ title, text, confirm, danger })",
            r#"<div class="button-row"><button type="button" class="secondary" data-confirm-sample>Recall fleet</button></div><p data-confirm-result role="status"></p>"#,
        ),
        sample(
            "Connection",
            "realtime.on(listener); realtime.onState(listener)",
            r#"<div class="button-row"><button type="button" class="secondary compact-button" data-link="live">Live</button><button type="button" class="secondary compact-button" data-link="reconnecting">Reconnecting</button><button type="button" class="secondary compact-button" data-link="offline">Offline</button><button type="button" class="secondary compact-button" data-maintenance>Maintenance</button></div>"#,
        ),
        scripted("Loading", "loading(target, label)", "loading"),
        scripted("Failed", "failure(target, error, retry)", "failure"),
        scripted("Empty", "emptyState(text)", "empty"),
        sample("Icons", "icon(name)", &format!(r#"<ul class="icon-list">{icons}</ul>"#)),
        "</div>".to_string(),
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn the_gallery_exists_only_for_developers() {
        for (developer_pages, expected) in [(true, StatusCode::OK), (false, StatusCode::NOT_FOUND)]
        {
            let mut state = test_state();
            state.developer_pages = developer_pages;
            let response = crate::build_router_with_state(state)
                .oneshot(Request::get(PATH).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
    }

    /// Compose runs the site with UNIVERSUS_ENV=production, and the site does not
    /// start without a name (deployment_contract.rs and `validate_runtime`).
    #[tokio::test]
    async fn production_has_no_gallery_and_no_pseudo_language() {
        let pseudo = crate::i18n::PSEUDO_TAG;
        let files = [
            crate::static_files::url("gallery.js"),
            crate::static_files::url(&format!("text-{pseudo}.js")),
        ];
        for (environment, developer) in [
            ("production", false),
            ("staging", false),
            ("Prod", false),
            ("devel", false),
            ("", false),
            ("development", true),
        ] {
            let state = crate::AppState::for_environment(test_auth_config(), environment).unwrap();
            assert_eq!(state.developer_pages, developer, "{environment}");
            let app = crate::build_router_with_state(state);
            let get = |path: &str| {
                let request = Request::get(path)
                    .header("cookie", format!("universus_lang={pseudo}"))
                    .body(Body::empty())
                    .unwrap();
                app.clone().oneshot(request)
            };
            let expected = if developer {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            };
            for path in [PATH, files[0], files[1]] {
                let status = get(path).await.unwrap().status();
                assert_eq!(status, expected, "{environment} {path}");
            }
            let page = get("/login").await.unwrap();
            let page = hyper::body::to_bytes(page.into_body()).await.unwrap();
            let page = String::from_utf8_lossy(&page);
            assert_eq!(page.contains(pseudo), developer, "{environment}");
            assert_eq!(page.contains("Pseudo"), developer, "{environment}");

            let choice = Request::post("/language")
                .header("host", "universus.test")
                .header("origin", "http://universus.test")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(format!("lang={pseudo}&next=%2F")))
                .unwrap();
            let status = app.clone().oneshot(choice).await.unwrap().status();
            assert_eq!(status == StatusCode::SEE_OTHER, developer, "{environment}");
        }
    }

    #[test]
    fn every_icon_and_sample_exists() {
        let icons = include_str!("../../static/icons.svg");
        let html = body();
        for part in html.split(".svg#").skip(1) {
            let name = part.split('"').next().unwrap();
            assert!(icons.contains(&format!(r#"id="{name}""#)), "{name}");
        }
        let script = &*crate::client::GALLERY_JS;
        for part in html.split("data-sample=\"").skip(1) {
            let name = part.split('"').next().unwrap();
            let filled = script.contains(&format!("put('{name}'"))
                || script.contains(&format!("[data-sample=\"{name}\"]"));
            assert!(filled, "{name}");
        }
    }

    #[test]
    fn players_never_get_the_samples() {
        assert!(crate::client::GALLERY_JS.contains("data-sample"));
        assert!(!crate::client::CLIENT_JS.contains("data-sample"));
    }
}
