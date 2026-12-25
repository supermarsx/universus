//! ADM-007 to ADM-013, RBA: who gets in when the secret address is known. Every
//! test runs for the own port and for the shared one.

// Each test file uses a part of it.
#[allow(dead_code)]
#[path = "stack.rs"]
mod stack;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use stack::{email, json_of, Browser, Stack, PASSWORD};

const SETTINGS: &str = "/api/admin/security/settings";

/// Neither pages nor data, whatever is asked.
async fn assert_outside(stack: &Stack, browser: &mut Browser, why: &str) {
    for path in ["", "/security", "/nowhere"] {
        let (status, page) = browser.page(stack, path).await;
        assert!(
            [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN].contains(&status),
            "{why}: {status}"
        );
        for part in ["data-view", "class=\"rail\"", "name=\"permissions\""] {
            assert!(!page.contains(part), "{why}: {part}");
        }
    }
    for path in ["dashboard", "security/settings", "audit", "users"] {
        let path = format!("/api/admin/{path}");
        let (status, answer) = browser.call(stack, Method::GET, &path, Value::Null).await;
        assert!(
            [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN].contains(&status),
            "{why}: {path} {status} {answer}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_address_alone_opens_nothing() {
    let stack = Stack::start().await;
    let slug = stack.slug();
    for (number, site) in stack.sites().into_iter().enumerate() {
        let name = |name: &str| format!("{name}{number}");
        let mut visitor = Browser::new(site, &slug);
        assert_outside(&stack, &mut visitor, "nobody").await;

        // A player with the right password gets no session at all.
        let player = name("Player");
        stack.register(&player).await;
        let (status, answer) = visitor.sign_in(&stack, &player, None).await;
        assert_eq!(
            (status, &answer["code"]),
            (StatusCode::FORBIDDEN, &json!("not_staff"))
        );
        assert!(visitor.cookies.is_empty());
        // Nor does a wrong password tell who is staff.
        for who in [player.as_str(), "Nobody"] {
            let body = json!({ "email": email(who), "password": "Wrong-Password-1" });
            let (status, answer) = visitor.send_sign_in(&stack, body).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{answer}");
        }

        // Staff without a second factor, and with one that nobody approved.
        let staff = name("Grace");
        let id = stack.register(&staff).await;
        stack.db.grant_staff_role(id, "superadmin").await;
        let mut browser = Browser::new(site, &slug);
        let (status, answer) = browser.sign_in(&stack, &staff, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(!answer.to_string().contains(browser.token()));
        assert_outside(&stack, &mut browser, "no second factor").await;
        assert!(browser
            .page(&stack, "")
            .await
            .1
            .contains("data-step-form=\"enrol\""));
        let secret = browser.enrol(&stack).await;
        assert_outside(&stack, &mut browser, "not approved").await;
        assert!(browser
            .page(&stack, "")
            .await
            .1
            .contains("data-step-form=\"approve\""));
        let (status, answer) = browser
            .post(
                &stack,
                "/api/admin/session/activation",
                json!({ "code": "WRONG" }),
            )
            .await;
        assert_eq!(answer["code"], "activation_code_invalid", "{status}");
        browser.confirm(&stack, &secret).await;
        let (status, _) = browser
            .post(&stack, "/api/admin/session", Value::Null)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_outside(&stack, &mut browser, "still not approved").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_right_ends_the_next_request() {
    let stack = Stack::start().await;
    // The database keeps the last superadmin.
    let keeper = stack.register("Keeper").await;
    stack.db.grant_staff_role(keeper, "superadmin").await;
    for (number, site) in stack.sites().into_iter().enumerate() {
        for (what, statement) in [
            (
                "Demoted",
                "DELETE FROM staff_role_grants WHERE user_id = $1",
            ),
            ("Banned", "UPDATE users SET is_banned = TRUE WHERE id = $1"),
            ("Locked", "DELETE FROM staff_sessions WHERE user_id = $1"),
            (
                "Factorless",
                "DELETE FROM auth_second_factors WHERE user_id = $1",
            ),
            (
                "Idle",
                "UPDATE staff_sessions SET last_used_at = now() - INTERVAL '16 minutes'
                 WHERE user_id = $1",
            ),
            (
                "Overdue",
                "UPDATE staff_sessions SET opened_at = now() - INTERVAL '9 hours'
                 WHERE user_id = $1",
            ),
        ] {
            let name = format!("{what}{number}");
            let mut staff = stack.staff_member(site, &name, "superadmin").await;
            assert_eq!(stack.sql.execute(statement, &[&staff.id]).await.unwrap(), 1);
            assert_outside(&stack, &mut staff.browser, &name).await;
            // Nor by signing in anew, for those who are no staff any more.
            if ["Demoted", "Banned"].contains(&what) {
                let mut again = Browser::new(site, &staff.browser.slug);
                let code = stack.fresh_code(&staff.secret).await;
                let (status, _) = again.sign_in(&stack, &name, Some(code)).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{name}");
                assert!(again.cookies.is_empty(), "{name}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_and_calls_follow_the_role() {
    let stack = Stack::start().await;
    for (number, site) in stack.sites().into_iter().enumerate() {
        let mut admin = stack
            .staff_member(site, &format!("Ada{number}"), "superadmin")
            .await;
        let mut support = stack
            .staff_member(site, &format!("Grace{number}"), "support")
            .await;
        for path in app_admin_web::pages::paths() {
            let path = path.trim_end_matches('/');
            assert_eq!(
                admin.browser.page(&stack, path).await.0,
                StatusCode::OK,
                "{path}"
            );
        }
        assert_eq!(
            admin.browser.page(&stack, "/nowhere").await.0,
            StatusCode::NOT_FOUND
        );
        let get = |browser: &Browser| {
            let mut browser = browser.clone();
            let stack = &stack;
            async move {
                browser
                    .call(stack, Method::GET, SETTINGS, Value::Null)
                    .await
                    .0
            }
        };
        assert_eq!(get(&admin.browser).await, StatusCode::OK);
        assert_eq!(get(&support.browser).await, StatusCode::FORBIDDEN);

        // The admin API of every area is behind the address, for staff only.
        let nobody = Browser::new(site, &stack.slug());
        let mut wrong = Vec::new();
        for path in [
            "bots",
            "bots/overview",
            "promotions",
            "shop/purchases?userId=1",
            "ads",
            "ads/counts",
            "ads/consent",
            "payments/orders",
            "mcp/tokens",
            "mcp/policy",
            "mcp/calls",
            "anticheat/rules",
            "anticheat/cases",
            "anticheat/appeals",
            "achievements",
        ] {
            let path = format!("/api/admin/{path}");
            let ask = |browser: &Browser| {
                let mut browser = browser.clone();
                let (stack, path) = (&stack, path.clone());
                async move { browser.call(stack, Method::GET, &path, Value::Null).await.0 }
            };
            let found = (ask(&admin.browser).await, ask(&nobody).await);
            if found != (StatusCode::OK, StatusCode::UNAUTHORIZED) {
                wrong.push((path, found));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");

        // Own sessions: both kinds are listed, and ending one works at once.
        let (_, sessions) = admin
            .browser
            .call(&stack, Method::GET, "/api/auth/sessions", Value::Null)
            .await;
        let own = sessions["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|session| session["current"] == true)
            .unwrap_or_else(|| panic!("{sessions}"));
        assert_eq!(own["staffSite"], true);
        let route = format!("/api/auth/sessions/{}", own["sessionId"].as_str().unwrap());
        // Somebody else's session is not theirs to end.
        support
            .browser
            .call(&stack, Method::DELETE, &route, Value::Null)
            .await;
        assert_eq!(get(&admin.browser).await, StatusCode::OK);
        let (status, answer) = admin
            .browser
            .call(&stack, Method::DELETE, &route, Value::Null)
            .await;
        assert!(status.is_success(), "{answer}");
        assert_eq!(get(&admin.browser).await, StatusCode::UNAUTHORIZED);

        // Signing out ends the session itself, not only the cookie.
        let copy = support.browser.clone();
        let (status, _) = support
            .browser
            .post(&stack, "/api/auth/logout", json!({}))
            .await;
        assert!(status.is_success());
        assert!(support.browser.cookies.is_empty());
        assert_eq!(copy.page(&stack, "").await.0, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_cookie_is_useless_here_and_a_staff_cookie_in_the_game() {
    let stack = Stack::start().await;
    for (number, site) in stack.sites().into_iter().enumerate() {
        let name = format!("Ada{number}");
        let mut staff = stack.staff_member(site, &name, "superadmin").await;
        // The same person in the game.
        let code = stack.fresh_code(&staff.secret).await;
        let origin = stack.shared.origin();
        let signed_in = stack
            .send(
                &stack.shared,
                Method::POST,
                "/game-api/api/auth/login",
                &[("origin", &origin), ("sec-fetch-site", "same-origin")],
                Some(&json!({ "email": email(&name), "password": PASSWORD, "code": code })),
            )
            .await;
        assert_eq!(signed_in.status(), StatusCode::OK);
        let cookies: Vec<String> = signed_in
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|value| {
                value
                    .to_str()
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect();
        let player_cookie = cookies.join("; ");
        let player_token = cookies
            .iter()
            .filter_map(|cookie| cookie.split_once('='))
            .find(|(_, value)| value.matches('.').count() == 2)
            .unwrap_or_else(|| panic!("{cookies:?}"));
        let game = [("cookie", player_cookie.as_str())];
        let overview = stack.send(&stack.shared, Method::GET, "/overview", &game, None);
        assert_eq!(overview.await.status(), StatusCode::OK);

        // Under its own name, under ours, and as a header.
        for (what, headers) in [
            ("player cookie", vec![("cookie", player_cookie.clone())]),
            (
                "renamed",
                vec![("cookie", format!("universus_staff={}", player_token.1))],
            ),
            (
                "header",
                vec![("authorization", format!("Bearer {}", staff.browser.token()))],
            ),
        ] {
            let headers: Vec<_> = headers
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            for path in ["", "/security", "/api/admin/session", "/api/auth/sessions"] {
                let path = format!("/{}{path}", staff.browser.slug);
                let answer = stack.send(site, Method::GET, &path, &headers, None).await;
                assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{what} {path}");
            }
        }
        let direct = stack
            .http
            .get(format!("{}/api/admin/session", stack.admin_api))
            .bearer_auth(player_token.1);
        assert_eq!(
            direct.send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        // The other way round.
        let staff_cookie = staff.browser.cookie();
        let renamed = format!("{}={}", player_token.0, staff.browser.token());
        for cookie in [&staff_cookie, &renamed] {
            let headers = [("cookie", cookie.as_str())];
            let page = stack.send(&stack.shared, Method::GET, "/overview", &headers, None);
            assert_eq!(page.await.status(), StatusCode::SEE_OTHER);
            let call = stack
                .send(
                    &stack.shared,
                    Method::GET,
                    "/game-api/api/planets",
                    &headers,
                    None,
                )
                .await;
            assert!([401, 403].contains(&call.status().as_u16()));
        }
        let game_route = stack
            .http
            .get(format!("{}/api/planets", stack.gateway))
            .bearer_auth(staff.browser.token());
        let answer = game_route.send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::FORBIDDEN);
        assert_eq!(json_of(answer).await["code"], "staff_session");

        // The cookie itself: for the secret address, scripts never see it.
        let mut again = Browser::new(site, &staff.browser.slug);
        let code = stack.fresh_code(&staff.secret).await;
        again.sign_in(&stack, &name, Some(code)).await;
        let origin = site.origin();
        let answer = stack
            .send(
                site,
                Method::POST,
                &format!("/{}/api/auth/logout", again.slug),
                &[("cookie", &again.cookie()), ("origin", &origin)],
                Some(&json!({})),
            )
            .await;
        let cookie = answer.headers()["set-cookie"].to_str().unwrap();
        for part in [
            &format!("Path=/{};", again.slug),
            "HttpOnly",
            "SameSite=Strict",
        ] {
            assert!(cookie.contains(part), "{cookie}");
        }
        assert_eq!(staff.browser.page(&stack, "").await.0, StatusCode::OK);
        staff
            .browser
            .post(&stack, "/api/auth/logout", json!({}))
            .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn other_sites_frames_and_host_tricks_get_nothing() {
    let stack = Stack::start().await;
    for (number, site) in stack.sites().into_iter().enumerate() {
        let mut staff = stack
            .staff_member(site, &format!("Ada{number}"), "superadmin")
            .await;
        let (_, before) = staff
            .browser
            .call(&stack, Method::GET, SETTINGS, Value::Null)
            .await;
        let cookie = staff.browser.cookie();
        let origin = site.origin();
        let host = site.host();
        let settings = format!("/{}{SETTINGS}", staff.browser.slug);
        let page = format!("/{}/security", staff.browser.slug);
        let change = json!({
            "idleMinutes": 60, "absoluteMinutes": 1440, "stepUpSeconds": 900,
            "allowedNetworks": [], "reason": "forged"
        });
        // Even with the cookie, which a browser would not send along.
        let foreign = format!("localhost.evil.example:{}", site.port);
        let numeric = format!("127.0.0.1:{}", site.port);
        let own = origin.as_str();
        for headers in [
            vec![],
            vec![("origin", "https://evil.example")],
            vec![("origin", "null")],
            vec![("origin", "http://localhost")],
            vec![("origin", own), ("sec-fetch-site", "cross-site")],
            vec![("origin", own), ("sec-fetch-site", "same-site")],
            vec![("origin", own), ("host", "evil.example")],
            vec![("origin", own), ("host", &foreign)],
            vec![("origin", own), ("host", &numeric)],
            vec![
                ("origin", own),
                ("host", "evil.example"),
                ("x-forwarded-host", &host),
                ("forwarded", "host=localhost"),
            ],
        ] {
            let mut headers = headers;
            headers.push(("cookie", &cookie));
            let answer = stack
                .send(site, Method::PUT, &settings, &headers, Some(&change))
                .await;
            // An unknown page. The player site refuses a foreign origin itself.
            let status = answer.status();
            assert!(
                [403, 404, 405].contains(&status.as_u16()),
                "{} {status} {headers:?}",
                site.mode
            );
            let body = answer.text().await.unwrap();
            assert!(
                !body.contains("idleMinutes") && !body.contains("step_up"),
                "{body}"
            );
        }
        for headers in [
            [("sec-fetch-dest", "iframe"), ("sec-fetch-mode", "navigate")],
            [
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "no-cors"),
            ],
            [("host", "evil.example"), ("x-forwarded-host", &host)],
        ] {
            let mut headers = headers.to_vec();
            headers.push(("cookie", &cookie));
            let answer = stack.send(site, Method::GET, &page, &headers, None).await;
            assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{headers:?}");
        }
        let (_, after) = staff
            .browser
            .call(&stack, Method::GET, SETTINGS, Value::Null)
            .await;
        assert_eq!(before["data"], after["data"]);

        // Every answer below the address refuses frames, caches, search engines
        // and referrers, errors included, and allows no other site to read it.
        for path in [
            "",
            "/security",
            "/nowhere",
            "/alive",
            "/assets/site.js",
            SETTINGS,
            "/api/x",
        ] {
            let path = format!("/{}{path}", staff.browser.slug);
            let answer = stack
                .send(site, Method::GET, &path, &[("cookie", &cookie)], None)
                .await;
            let header = |name: &str| {
                answer
                    .headers()
                    .get(name)
                    .map(|value| value.to_str().unwrap().to_string())
                    .unwrap_or_default()
            };
            let policy = header("content-security-policy");
            for part in [
                "default-src 'none'",
                "frame-ancestors 'none'",
                "script-src 'self';",
            ] {
                assert!(policy.contains(part), "{path}: {policy}");
            }
            assert!(
                !policy.contains("unsafe") && !policy.contains("http"),
                "{policy}"
            );
            assert_eq!(header("x-frame-options"), "DENY", "{path}");
            assert_eq!(header("cache-control"), "no-store", "{path}");
            assert_eq!(header("referrer-policy"), "no-referrer", "{path}");
            assert!(header("x-robots-tag").contains("noindex"), "{path}");
            assert_eq!(header("access-control-allow-origin"), "", "{path}");
            assert_eq!(answer.headers().get_all("cache-control").iter().count(), 1);
        }
    }
}

/// The address list for staff counts the browser, not what it claims to be.
#[tokio::test(flavor = "multi_thread")]
async fn a_forged_client_address_and_other_api_routes_stay_out() {
    let stack = Stack::start().await;
    for (number, site) in stack.sites().into_iter().enumerate() {
        let mut staff = stack
            .staff_member(site, &format!("Ada{number}"), "superadmin")
            .await;
        let slug = staff.browser.slug.clone();
        for path in [
            "/api/auth/refresh",
            "/api/auth/register",
            "/api/auth/password/change",
            "/api/../api/auth/refresh",
            "/api/admin/%2e%2e/auth/refresh",
            "/api/admin/..%2fauth/refresh",
            "/api//auth/refresh",
        ] {
            let (status, answer) = staff.browser.post(&stack, path, json!({})).await;
            assert!(
                [400, 401, 403, 404].contains(&status.as_u16()),
                "{path} {status} {answer}\n{}",
                stack.logs()
            );
            assert!(answer.get("data").is_none(), "{path} {answer}");
        }
        stack
            .sql
            .execute(
                "UPDATE staff_security_settings SET allowed_networks = '{203.0.113.0/24}'",
                &[],
            )
            .await
            .unwrap();
        let cookie = staff.browser.cookie();
        for forged in [None, Some("203.0.113.7")] {
            let mut headers = vec![("cookie", cookie.as_str())];
            headers.extend(forged.map(|address| ("x-forwarded-for", address)));
            let answer = stack
                .send(site, Method::GET, &format!("/{slug}"), &headers, None)
                .await;
            assert_eq!(answer.status(), StatusCode::FORBIDDEN);
            assert!(answer.text().await.unwrap().contains("No access from here"));
        }
        stack.staff_command(&["allow-all-addresses"]);
        assert_eq!(staff.browser.page(&stack, "").await.0, StatusCode::OK);
    }
}
