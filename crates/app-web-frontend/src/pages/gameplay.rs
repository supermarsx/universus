//! Colony, research, shipyard, fleet and galaxy pages.

use super::{AccessLevel, RouteEntry};

pub(crate) const ROUTES: &[RouteEntry] = &[
    RouteEntry {
        path: "/overview",
        title: "Overview",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 10,
    },
    RouteEntry {
        path: "/overview.html",
        title: "Overview",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 10,
    },
    RouteEntry {
        path: "/buildings",
        title: "Buildings",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 20,
    },
    RouteEntry {
        path: "/buildings.html",
        title: "Buildings",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 20,
    },
    RouteEntry {
        path: "/research",
        title: "Research",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 30,
    },
    RouteEntry {
        path: "/research.html",
        title: "Research",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 30,
    },
    RouteEntry {
        path: "/shipyard",
        title: "Shipyard",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 40,
    },
    RouteEntry {
        path: "/shipyard.html",
        title: "Shipyard",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 40,
    },
    RouteEntry {
        path: "/fleet",
        title: "Fleet",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 50,
    },
    RouteEntry {
        path: "/fleet.html",
        title: "Fleet",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 50,
    },
    RouteEntry {
        path: "/galaxy",
        title: "Galaxy",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 60,
    },
    RouteEntry {
        path: "/galaxy.html",
        title: "Galaxy",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 60,
    },
    RouteEntry {
        path: "/defences",
        title: "Defences",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 45,
    },
    RouteEntry {
        path: "/moons",
        title: "Moons",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 62,
    },
    RouteEntry {
        path: "/missiles",
        title: "Missiles",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 64,
    },
    RouteEntry {
        path: "/reports",
        title: "Reports",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 66,
    },
    RouteEntry {
        path: "/simulator",
        title: "Simulator",
        access: AccessLevel::Authenticated,
        nav_section: Some("game"),
        nav_order: 68,
    },
    RouteEntry {
        path: "/vacation",
        title: "Vacation",
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order: 135,
    },
];

/// The scripts fill these pages. `data-view` names the view.
pub(crate) fn body_for(title: &str) -> Option<String> {
    let view = match title {
        "Overview" => "overview",
        "Buildings" => "buildings",
        "Research" => "research",
        "Shipyard" => "shipyard",
        "Defences" => "defences",
        "Fleet" => "fleet",
        "Galaxy" => "galaxy",
        "Moons" => "moons",
        "Missiles" => "missiles",
        "Reports" => "reports",
        "Vacation" => "vacation",
        "Simulator" => "simulator",
        _ => return None,
    };
    Some(format!(
        r#"<div data-view="{view}"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>{{{{gameplay.loading}}}}</div></div>"#
    ))
}

#[cfg(test)]
mod tests {
    use crate::build_router_with_state;
    use crate::client::CLIENT_JS;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{
        header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, HOST, ORIGIN},
        HeaderMap, Request, StatusCode,
    };
    use axum::response::IntoResponse;
    use axum::{Json, Router};
    use game_economy::units::{Unit, UnitClass};
    use game_economy::{Building, Technology};
    use tower::ServiceExt;

    #[tokio::test]
    async fn every_page_needs_a_player_and_names_its_view() {
        for entry in super::ROUTES {
            let open = |token: Option<String>| {
                let mut request = Request::get(entry.path);
                if let Some(token) = token {
                    request = request.header(AUTHORIZATION, format!("Bearer {token}"));
                }
                test_router().oneshot(request.body(Body::empty()).unwrap())
            };
            let refused = open(None).await.unwrap();
            assert_eq!(refused.status(), StatusCode::SEE_OTHER, "{}", entry.path);
            let page = open(Some(user_token())).await.unwrap();
            assert_eq!(page.status(), StatusCode::OK, "{}", entry.path);
            let html = hyper::body::to_bytes(page.into_body()).await.unwrap();
            let html = String::from_utf8_lossy(&html);
            let view = entry.title.to_lowercase();
            assert!(html.contains(&format!("data-view=\"{view}\"")), "{view}");
            assert!(
                CLIENT_JS.contains(&format!("registerView('{view}'")),
                "{view}"
            );
        }
    }

    /// A building, technology or unit that is added to the rules needs a name
    /// and an icon here, or players see its key.
    #[test]
    fn everything_in_the_rules_has_a_name_and_an_icon() {
        let texts: serde_json::Value =
            serde_json::from_str(include_str!("../../locales/en-US/gameplay.json")).unwrap();
        let icons = include_str!("../../static/icons.svg");
        let buildings = Building::ALL.iter().map(|item| ("building", item.key()));
        let technologies = Technology::ALL.iter().map(|item| ("tech", item.key()));
        let units = Unit::ALL.iter().map(|item| ("unit", item.key()));
        for (kind, key) in buildings.chain(technologies).chain(units) {
            let name = format!("gameplay.{kind}.{key}");
            assert!(texts[&name].is_string(), "{name}");
            let about = format!("gameplay.{kind}_about.{key}");
            assert!(texts[&about].is_string(), "{about}");
            let icon = format!("id=\"{}-{key}\"", &kind[..1]);
            assert!(icons.contains(&icon), "{icon}");
        }
        for (list, class) in [
            ("FLYING", UnitClass::Ship),
            ("DEFENCES", UnitClass::Defence),
            ("MISSILES", UnitClass::Missile),
        ] {
            let listed = CLIENT_JS
                .split(&format!("const {list} = ["))
                .nth(1)
                .and_then(|rest| rest.split(']').next())
                .unwrap();
            let listed: Vec<_> = listed
                .split(", ")
                .map(|key| key.trim_matches('\''))
                .collect();
            let mut rules: Vec<_> = Unit::of_class(class)
                .filter(|unit| class != UnitClass::Ship || unit.spec().is_mobile())
                .map(Unit::key)
                .collect();
            // The catalogue presents Ion before Gauss. Keep the simulation's
            // original unit order for deterministic battle replays.
            if class == UnitClass::Defence {
                let ion = rules.iter().position(|key| *key == "ion_cannon").unwrap();
                let gauss = rules.iter().position(|key| *key == "gauss_cannon").unwrap();
                if gauss < ion {
                    rules.swap(gauss, ion);
                }
            }
            assert_eq!(listed, rules, "{list}");
        }
    }

    #[tokio::test]
    async fn durable_progression_journey_uses_the_same_origin_bridge() {
        let token = user_token();
        let expected_authorization = format!("Bearer {token}");
        let catalog = (0..16)
            .map(|index| {
                serde_json::json!({
                    "buildingType": format!("building{index}"),
                    "name": format!("Building {index}"),
                    "currentLevel": 0,
                    "nextLevel": 1,
                    "available": true,
                    "quote": {
                        "planetId": "p-1",
                        "buildingType": format!("building{index}"),
                        "name": format!("Building {index}"),
                        "currentLevel": 0,
                        "nextLevel": 1,
                        "metal": 60,
                        "crystal": 15,
                        "deuterium": 0,
                        "energyRequired": 0,
                        "timeSeconds": 108
                    }
                })
            })
            .collect::<Vec<_>>();

        let read_authorization = expected_authorization.clone();
        let quote_authorization = expected_authorization.clone();
        let build_authorization = expected_authorization.clone();
        let upstream = Router::new()
            .route(
                "/api/planets/p-1/buildings",
                axum::routing::get(move |headers: HeaderMap| {
                    let catalog = catalog.clone();
                    let expected = read_authorization.clone();
                    async move {
                        if headers.get(AUTHORIZATION).and_then(|value| value.to_str().ok())
                            != Some(expected.as_str())
                        {
                            return (
                                StatusCode::UNAUTHORIZED,
                                Json(serde_json::json!({"success": false, "error": "Unauthorized"})),
                            )
                                .into_response();
                        }
                        (
                            StatusCode::OK,
                            Json(serde_json::json!({"success": true, "data": catalog})),
                        )
                            .into_response()
                    }
                }),
            )
            .route(
                "/api/planets/p-1/build-quote",
                axum::routing::post(
                    move |headers: HeaderMap, Json(body): Json<serde_json::Value>| {
                        let expected = quote_authorization.clone();
                        async move {
                            if headers
                                .get(AUTHORIZATION)
                                .and_then(|value| value.to_str().ok())
                                != Some(expected.as_str())
                                || body["buildingType"] != "metalMine"
                            {
                                return (
                                    StatusCode::BAD_REQUEST,
                                    Json(serde_json::json!({"success": false, "error": "bad request"})),
                                )
                                    .into_response();
                            }
                            (
                                StatusCode::OK,
                                Json(serde_json::json!({
                                    "success": true,
                                    "data": {
                                        "planetId": "p-1", "buildingType": "metalMine",
                                        "name": "Metal Mine", "currentLevel": 0, "nextLevel": 1,
                                        "metal": 60, "crystal": 15, "deuterium": 0,
                                        "energyRequired": 0, "timeSeconds": 108
                                    }
                                })),
                            )
                                .into_response()
                        }
                    },
                ),
            )
            .route(
                "/api/planets/p-1/build",
                axum::routing::post(
                    move |headers: HeaderMap, Json(body): Json<serde_json::Value>| {
                        let expected = build_authorization.clone();
                        async move {
                            if headers
                                .get(AUTHORIZATION)
                                .and_then(|value| value.to_str().ok())
                                != Some(expected.as_str())
                                || body["buildingType"] != "metalMine"
                            {
                                return (
                                    StatusCode::BAD_REQUEST,
                                    Json(serde_json::json!({"success": false, "error": "bad request"})),
                                )
                                    .into_response();
                            }
                            (
                                StatusCode::OK,
                                Json(serde_json::json!({
                                    "success": true,
                                    "data": {
                                        "queueId": "q-1", "planetId": "p-1",
                                        "buildingType": "metalMine", "levelTarget": 1,
                                        "finishesInSeconds": 108, "queued": true
                                    }
                                })),
                            )
                                .into_response()
                        }
                    },
                ),
            );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(upstream.into_make_service());
        let server = tokio::spawn(async move {
            let _ = server.await;
        });
        let mut state = test_state();
        state.api_gateway_url = format!("http://{address}");
        let app = build_router_with_state(state);

        let page = app
            .clone()
            .oneshot(
                Request::get("/buildings")
                    .header(COOKIE, format!("universus_token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        let page = hyper::body::to_bytes(page.into_body()).await.unwrap();
        let page = String::from_utf8(page.to_vec()).unwrap();
        assert!(page.contains("data-view=\"buildings\""));

        let catalogue = app
            .clone()
            .oneshot(
                Request::get("/game-api/api/planets/p-1/buildings")
                    .header(COOKIE, format!("universus_token={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(catalogue.status(), StatusCode::OK);
        let catalogue = hyper::body::to_bytes(catalogue.into_body()).await.unwrap();
        let catalogue: serde_json::Value = serde_json::from_slice(&catalogue).unwrap();
        assert_eq!(catalogue["data"].as_array().unwrap().len(), 16);

        let same_origin_post = |path: &'static str, body: &'static str| {
            Request::post(path)
                .header(HOST, "universus.test")
                .header(ORIGIN, "http://universus.test")
                .header("sec-fetch-site", "same-origin")
                .header(COOKIE, format!("universus_token={token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .unwrap()
        };
        let quote = app
            .clone()
            .oneshot(same_origin_post(
                "/game-api/api/planets/p-1/build-quote",
                r#"{"buildingType":"metalMine"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(quote.status(), StatusCode::OK);
        let quote = hyper::body::to_bytes(quote.into_body()).await.unwrap();
        let quote: serde_json::Value = serde_json::from_slice(&quote).unwrap();
        assert_eq!(quote["data"]["metal"], 60);
        assert_eq!(quote["data"]["timeSeconds"], 108);

        let queued = app
            .oneshot(same_origin_post(
                "/game-api/api/planets/p-1/build",
                r#"{"buildingType":"metalMine"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(queued.status(), StatusCode::OK);
        let queued = hyper::body::to_bytes(queued.into_body()).await.unwrap();
        let queued: serde_json::Value = serde_json::from_slice(&queued).unwrap();
        assert_eq!(queued["data"]["queueId"], "q-1");
        assert_eq!(queued["data"]["queued"], true);
        server.abort();
    }
}
