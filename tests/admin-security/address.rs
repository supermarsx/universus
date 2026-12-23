//! ADM-003, ADM-005, ADM-006: the secret address. Nothing tells that there is
//! one, nothing tells which one, and a replaced one is gone at once.

// Each test file uses a part of it.
#[allow(dead_code)]
#[path = "stack.rs"]
mod stack;

use std::time::Instant;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use stack::{slug_in, Browser, Site, Stack};

/// Everything of an answer that a visitor can compare, with the asked path left
/// out, because the visitor knows it.
async fn fingerprint(
    stack: &Stack,
    site: &Site,
    method: &Method,
    path: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, Vec<(String, String)>, String) {
    let answer = stack.send(site, method.clone(), path, headers, None).await;
    let status = answer.status();
    let first = path.trim_start_matches('/').split('/').next().unwrap();
    // The whole path first: a later part may repeat the first one.
    let hide = |text: &str| text.replace(path, "PATH").replace(first, "ASKED");
    let mut names: Vec<_> = answer
        .headers()
        .iter()
        .filter(|(name, _)| *name != "date")
        .map(|(name, value)| {
            let value = value.to_str().unwrap();
            // Random for every request, so only its presence and form can tell anything.
            if name == "x-request-id" {
                let is_id = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
                assert!(value.len() == 32 && value.bytes().all(is_id), "{value}");
                return (name.to_string(), "RANDOM".to_string());
            }
            (name.to_string(), hide(value))
        })
        .collect();
    names.sort();
    let mut text = answer.text().await.unwrap();
    // The time of the server, like the header above.
    for (before, after) in [
        (r#"name="server-time" content=""#, "\""),
        ("<time data-server-clock>", "</time>"),
    ] {
        if let Some(from) = text.find(before).map(|at| at + before.len()) {
            let to = from + text[from..].find(after).unwrap();
            text.replace_range(from..to, "TIME");
        }
    }
    (status, names, hide(&text))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_address_is_any_unknown_page() {
    let stack = Stack::start().await;
    let slug = stack.slug();
    let last = if slug.ends_with('a') { "b" } else { "a" };
    let near = format!("{}{last}", &slug[..31]);
    let wrong = [
        "abcdefghijklmnopqrstuvwxyz234567".to_string(),
        near,
        slug.to_uppercase(),
        slug[..31].to_string() + "%61",
        "q3v7mzk2ytr6hw5cbn4xgd2fj7lsp3ae".to_string(),
    ];
    for site in stack.sites() {
        let foreign = [("host", "evil.example")];
        let framed = [("sec-fetch-dest", "iframe")];
        for tail in [
            "",
            "/",
            "/security",
            "/alive",
            "/assets/site.js",
            "/api/auth/login",
            "/api/admin/session",
        ] {
            for method in [
                Method::GET,
                Method::HEAD,
                Method::POST,
                Method::PUT,
                Method::DELETE,
                Method::OPTIONS,
                Method::PATCH,
                Method::TRACE,
                Method::from_bytes(b"PROPFIND").unwrap(),
            ] {
                let path = |first: &str| format!("/{first}{tail}");
                // Of the same length, because the page repeats what was asked.
                let unknown = |wrong: &str| path(&"z".repeat(wrong.len()));
                for wrong in &wrong {
                    let expected = fingerprint(&stack, site, &method, &unknown(wrong), &[]).await;
                    assert!(!expected.0.is_success(), "{method} {tail}");
                    let answer = fingerprint(&stack, site, &method, &path(wrong), &[]).await;
                    assert_eq!(answer, expected, "{} {method} {wrong}{tail}", site.mode);
                }
                // The right one, asked in a way that no visitor would.
                for headers in [&foreign, &framed] {
                    let expected =
                        fingerprint(&stack, site, &method, &unknown(&slug), headers).await;
                    let answer = fingerprint(&stack, site, &method, &path(&slug), headers).await;
                    assert_eq!(answer, expected, "{} {method} {tail}", site.mode);
                }
            }
        }
        // The first part of the path has to be the address, not a later one.
        for path in [
            format!("//{slug}"),
            format!("/x/{slug}"),
            format!("/?{slug}"),
        ] {
            let status = stack.open(site, &path).await;
            let text = stack.send(site, Method::GET, &path, &[], None).await;
            assert!(!text.text().await.unwrap().contains("Staff login"));
            assert_ne!(status, StatusCode::UNAUTHORIZED, "{path}");
        }
        assert_eq!(
            stack.open(site, &format!("/{slug}")).await,
            StatusCode::UNAUTHORIZED
        );
    }
}

/// Whoever tries the usual addresses must not learn that there is a secret one.
#[tokio::test(flavor = "multi_thread")]
async fn admin_is_an_unknown_page_for_every_method() {
    let stack = Stack::start().await;
    let methods = [
        "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE", "PROPFIND",
    ];
    for site in stack.sites() {
        let origin = site.origin();
        for path in [
            "/admin",
            "/admin/",
            "/admin/users",
            "/admin/dashboard/",
            "/admin/api/admin/session",
            "/admin.html",
            "/Admin",
        ] {
            let first = path.trim_start_matches('/').split('/').next().unwrap();
            let unknown = path.replacen(first, &"z".repeat(first.len()), 1);
            for method in methods {
                let method = Method::from_bytes(method.as_bytes()).unwrap();
                for headers in [
                    &[][..],
                    &[("origin", origin.as_str())],
                    &[("origin", "https://evil.example")],
                    &[("cookie", "universus_staff=x; universus_token=y")],
                ] {
                    let answer = fingerprint(&stack, site, &method, path, headers).await;
                    let expected = fingerprint(&stack, site, &method, &unknown, headers).await;
                    assert_eq!(answer, expected, "{} {method} {path}", site.mode);
                }
            }
        }
    }
}

/// Compares the time of answers for a near miss, a random address and another
/// unknown page. All are asked in turn, so that load hits them alike.
#[tokio::test(flavor = "multi_thread")]
async fn the_time_of_an_answer_tells_nothing() {
    const ROUNDS: usize = 400;
    let stack = Stack::start().await;
    let slug = stack.slug();
    let last = if slug.ends_with('a') { "b" } else { "a" };
    let paths = [
        "/nothing-here-nothing-here-nothin".to_string(),
        format!("/{}{last}", &slug[..31]),
        "/q3v7mzk2ytr6hw5cbn4xgd2fj7lsp3ae".to_string(),
    ];
    for site in stack.sites() {
        let mut times = [const { Vec::new() }; 3];
        for round in 0..ROUNDS + 20 {
            for turn in 0..paths.len() {
                let which = (round + turn) % paths.len();
                let start = Instant::now();
                let answer = stack
                    .send(site, Method::GET, &paths[which], &[], None)
                    .await;
                answer.bytes().await.unwrap();
                if round >= 20 {
                    times[which].push(start.elapsed().as_secs_f64() * 1e6);
                }
            }
        }
        let quartiles = times.map(|mut times| {
            times.sort_by(f64::total_cmp);
            [ROUNDS / 4, ROUNDS / 2, ROUNDS * 3 / 4].map(|index| times[index])
        });
        println!("{}: quartiles in microseconds {quartiles:.0?}", site.mode);
        let [low, reference, high] = quartiles[0];
        for [_, median, _] in &quartiles[1..] {
            let noise = (high - low).max(reference * 0.1);
            assert!(
                (median - reference).abs() < noise,
                "{}: {quartiles:.0?}",
                site.mode
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_but_the_host_command_shows_the_address() {
    let stack = Stack::start().await;
    let slug = stack.slug();
    let digest = platform_auth::site_slug_digest(&slug);
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut staff = stack.staff_member(&stack.shared, "Ada", "superadmin").await;

    // Everything public, and everything it links to.
    let mut open: Vec<(String, String)> = Vec::new();
    for path in [
        "/",
        "/index.html",
        "/login",
        "/register",
        "/forgot-password",
        "/reset-password",
        "/verify-email",
        "/confirm-email",
        "/undo-email",
        "/oauth/callback/google",
        "/oauth/register",
        "/conditions",
        "/terms",
        "/privacy-policy",
        "/health",
        "/ready",
        "/metrics",
        "/robots.txt",
        "/sitemap.xml",
        "/favicon.ico",
        "/manifest.json",
        "/.well-known/security.txt",
        "/admin",
        "/api/nav",
        "/overview",
        "/nowhere",
        "/static/",
        "/game-api/health",
        "/game-api/api/admin/session",
        "/game-api/api/admin/site-address",
        "/%zz",
        "/game-api/api/auth/login",
    ] {
        for host in [
            stack.shared.port,
            stack.own.port,
            port_of(&stack.gateway),
            port_of(&stack.admin_api),
        ] {
            open.push((format!("http://127.0.0.1:{host}"), path.to_string()));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut scanned = 0;
    while let Some((host, path)) = open.pop() {
        if !seen.insert((host.clone(), path.clone())) {
            continue;
        }
        for cookie in ["", "universus_staff=x"] {
            let answer = stack
                .http
                .get(format!("{host}{path}"))
                .header(
                    "host",
                    host.trim_start_matches("http://")
                        .replace("127.0.0.1", "localhost"),
                )
                .header("cookie", cookie)
                .send()
                .await
                .unwrap();
            let headers = format!("{:?}", answer.headers());
            let bytes = answer.bytes().await.unwrap();
            let body = String::from_utf8_lossy(&bytes);
            assert!(!headers.contains(&slug), "{host}{path} {headers}");
            assert!(!body.contains(&slug), "{host}{path}");
            scanned += 1;
            for attribute in ["href=\"/", "src=\"/", "content=\"/"] {
                for part in body.split(attribute).skip(1) {
                    let link = part.split(['"', '#']).next().unwrap();
                    open.push((host.clone(), format!("/{link}")));
                }
            }
        }
    }
    assert!(scanned > 200, "{scanned}");

    // The admin API tells services how to recognise the address, and staff not
    // even that.
    let answer = stack
        .http
        .get(format!("{}/api/admin/site-address", stack.admin_api));
    assert_eq!(
        stack::json_of(answer.send().await.unwrap()).await["data"]["digest"],
        digest
    );
    for path in [
        "session",
        "dashboard",
        "audit",
        "security/settings",
        "configuration",
        "staff",
        "roles",
        "site-address",
    ] {
        let path = format!("/api/admin/{path}");
        let (_, answer) = staff
            .browser
            .call(&stack, Method::GET, &path, Value::Null)
            .await;
        assert!(!answer.to_string().contains(&slug), "{path}");
    }

    // Replaced both ways, so that the log would show the old and the new one.
    staff.browser.confirm(&stack, &staff.secret).await;
    let (status, answer) = staff
        .browser
        .post(
            &stack,
            "/api/admin/security/site-address/rotation",
            json!({ "reason": "a laptop was lost" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let second = stack.slug();
    assert!(slug != second);
    let third = slug_in(&stack.staff_command(&["rotate-address"]));
    for site in stack.sites() {
        for slug in [&slug, &second, &third] {
            stack.open(site, &format!("/{slug}")).await;
        }
    }
    let log = stack.logs();
    assert!(log.len() > 1000);
    let entries = stack
        .sql
        .query("SELECT entry::TEXT FROM staff_audit_log AS entry", &[])
        .await
        .unwrap();
    let audit: String = entries.iter().map(|row| row.get::<_, String>(0)).collect();
    assert_eq!(audit.matches("security.site_address_changed").count(), 2);
    for (which, slug) in [("first", &slug), ("second", &second), ("third", &third)] {
        assert!(!answer.to_string().contains(slug.as_str()));
        assert!(!audit.contains(slug.as_str()), "{which}");
        let line = log.lines().find(|line| line.contains(slug.as_str()));
        assert_eq!(line, None, "{which}");
    }
}

fn port_of(url: &str) -> u16 {
    url.rsplit(':').next().unwrap().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_address_ends_links_pages_and_sessions_at_once() {
    let stack = Stack::start().await;
    let slug = stack.slug();
    let mut first = stack.staff_member(&stack.own, "Ada", "superadmin").await;
    let mut second = stack.staff_member(&stack.shared, "Grace", "mod").await;
    let body = json!({ "reason": "it was in a screenshot" });
    let route = "/api/admin/security/site-address/rotation";

    // Not for lower staff, not without a fresh confirmation, not without a reason.
    let (status, answer) = second.browser.post(&stack, route, body.clone()).await;
    assert_eq!(
        (status, &answer["code"]),
        (StatusCode::FORBIDDEN, &json!("permission_denied"))
    );
    stack
        .sql
        .execute(
            "UPDATE auth_sessions SET authenticated_at = now() - INTERVAL '6 minutes'",
            &[],
        )
        .await
        .unwrap();
    let (_, answer) = first.browser.post(&stack, route, body.clone()).await;
    assert_eq!(answer["code"], "step_up_required");
    first.browser.confirm(&stack, &first.secret).await;
    let (_, answer) = first
        .browser
        .post(&stack, route, json!({ "reason": " " }))
        .await;
    assert_eq!(answer["code"], "reason_required");
    assert_eq!(stack.slug(), slug);

    let tokens = [first.browser.token(), second.browser.token()].map(str::to_string);
    let (status, answer) = first.browser.post(&stack, route, body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // The very next request, on both ports: links, pages, scripts and calls.
    for (site, browser) in [
        (&stack.own, &mut first.browser),
        (&stack.shared, &mut second.browser),
    ] {
        for path in ["", "/security", "/alive", "/assets/site.js"] {
            let (status, page) = browser.page(&stack, path).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{} {path}", site.mode);
            assert!(!page.contains("Ada") && !page.contains("Grace"));
        }
        let (status, answer) = browser
            .call(&stack, Method::GET, "/api/admin/session", Value::Null)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    }
    let new = stack.slug();
    assert_ne!(new, slug);
    for token in tokens {
        let direct = stack
            .http
            .get(format!("{}/api/admin/session", stack.admin_api))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(direct.status(), StatusCode::UNAUTHORIZED);
        for site in stack.sites() {
            let mut browser = Browser::new(site, &new);
            browser
                .cookies
                .insert("universus_staff".into(), token.clone());
            let (status, page) = wait_for_sign_in(&stack, &browser).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
            assert!(page.contains("Staff login"));
        }
    }
    // And the way in again.
    let mut again = Browser::new(&stack.own, &new);
    let code = stack.fresh_code(&first.secret).await;
    let (status, answer) = again.sign_in(&stack, "Ada", Some(code)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

/// A site learns a new address within its next question, about a second later.
async fn wait_for_sign_in(stack: &Stack, browser: &Browser) -> (StatusCode, String) {
    for _ in 0..50 {
        let answer = browser.page(stack, "").await;
        if answer.0 != StatusCode::NOT_FOUND {
            return answer;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the new address never worked");
}
