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
];

pub(crate) fn body_for(title: &str) -> Option<String> {
    let body = match title {
        "Overview" => r#"<div id="terrain-level-banner" data-view="overview"><div id="resources" class="loading-state"><span class="spinner" aria-hidden="true"></span>Synchronizing resources…</div><div id="planet-info" class="sr-only">Planet profile pending</div></div>"#.to_string(),
        "Buildings" => r#"<div id="building-list" data-view="buildings"><div id="build-queue" class="loading-state"><span class="spinner" aria-hidden="true"></span>Preparing construction controls…</div></div>"#.to_string(),
        "Research" => r#"<div id="research-tree" data-view="research"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>Resolving technology matrix…</div></div>"#.to_string(),
        "Shipyard" => r#"<div id="ship-list" data-view="shipyard"><div id="defense-list" class="sr-only">Defense production uses the shared shipyard catalogue.</div><div id="shipyard-queue" class="loading-state"><span class="spinner" aria-hidden="true"></span>Opening orbital shipyard…</div></div>"#.to_string(),
        "Fleet" => r#"<div id="fleet-movements" data-view="fleet"><div id="fleet-dispatch" class="loading-state"><span class="spinner" aria-hidden="true"></span>Connecting to fleet telemetry…</div></div>"#.to_string(),
        "Galaxy" => r#"<div id="galaxy-view" class="galaxy-shell" data-view="galaxy"><form id="galaxy-controls" class="toolbar"><button type="button" id="galaxy-prev" class="secondary" aria-label="Previous system">←</button><label>Galaxy <input type="number" name="galaxy" id="galaxy-num" min="1" max="9" value="1" required></label><label>System <input type="number" name="system" id="system-num" min="1" max="499" value="120" required></label><button type="submit" id="galaxy-go">Scan</button><button type="button" id="galaxy-next" class="secondary" aria-label="Next system">→</button><span id="galaxy-status" role="status" aria-live="polite"></span></form><div id="galaxy-slot-thumbnails" class="galaxy-slot-grid" role="group" aria-label="Galaxy slot thumbnails"><div class="loading-state"><span class="spinner" aria-hidden="true"></span>Scanning system…</div></div></div>"#.to_string(),
        _ => return None,
    };
    Some(body)
}

#[cfg(test)]
mod tests {
    use crate::build_router_with_state;
    use crate::client::CLIENT_JS;
    use crate::pages::page_body_for;
    use crate::test_support::*;
    use axum::body::Body;
    use axum::http::{
        header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, HOST, ORIGIN},
        HeaderMap, Request, StatusCode,
    };
    use axum::response::IntoResponse;
    use axum::{Json, Router};
    use tower::ServiceExt;

    #[tokio::test]
    async fn overview_requires_auth() {
        let app = test_router();
        let resp = app
            .oneshot(Request::get("/overview").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    }

    #[tokio::test]
    async fn overview_with_valid_token() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/overview")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Overview"));
        assert!(html.contains("player1"));
        assert!(html.contains("resources"));
        assert!(html.contains("terrain-level-banner"));
    }

    #[tokio::test]
    async fn buildings_with_valid_token() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/buildings")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Buildings"));
        assert!(html.contains("build-queue"));
    }

    #[tokio::test]
    async fn galaxy_with_valid_token() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/galaxy")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("galaxy-view"));
        assert!(html.contains("galaxy-controls"));
        assert!(html.contains("galaxy-slot-thumbnails"));
    }

    #[tokio::test]
    async fn fleet_with_valid_token() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/fleet")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("fleet-movements"));
    }

    #[tokio::test]
    async fn html_extension_route_works() {
        let app = test_router();
        let token = user_token();
        let resp = app
            .oneshot(
                Request::get("/buildings.html")
                    .header("Authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(resp.into_body()).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Buildings"));
    }

    #[test]
    fn page_body_for_overview() {
        let body = page_body_for("Overview");
        assert!(body.contains("resources"));
        assert!(body.contains("planet-info"));
        assert!(body.contains("terrain-level-banner"));
    }

    #[test]
    fn page_body_for_galaxy() {
        let body = page_body_for("Galaxy");
        assert!(body.contains("galaxy-view"));
        assert!(body.contains("galaxy-controls"));
        assert!(body.contains("galaxy-slot-thumbnails"));
        assert!(body.contains("galaxy-slot-thumbnail"));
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
        assert!(crate::client::CLIENT_JS
            .contains("/api/planets/${encodeURIComponent(planet.id)}/build-quote"));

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

    #[test]
    fn fleet_dispatch_reuses_idempotency_key_and_exposes_runtime_controls() {
        for contract in [
            "let pendingFleetLaunch = null",
            "pendingFleetLaunch.fingerprint !== launchFingerprint",
            "commandId: pendingFleetLaunch.commandId",
            "pendingFleetLaunch = null",
            "Retrying unchanged orders will reuse the same command",
            "/api/fleet/${encodeURIComponent(fleetId)}/events",
            "/api/fleet/${encodeURIComponent(fleetId)}/recall",
            "fleet.status === 'outbound'",
            "withButtonLock(recall",
            "Mission timeline",
        ] {
            assert!(
                CLIENT_JS.contains(contract),
                "missing fleet UI contract {contract}"
            );
        }
    }

    #[test]
    fn gameplay_views_are_progressive_and_contract_wired() {
        for (title, view) in [
            ("Overview", "overview"),
            ("Buildings", "buildings"),
            ("Research", "research"),
            ("Shipyard", "shipyard"),
            ("Fleet", "fleet"),
            ("Galaxy", "galaxy"),
        ] {
            let body = page_body_for(title);
            assert!(
                body.contains(&format!("data-view=\"{view}\"")),
                "{title} must declare its progressive view"
            );
            assert!(!body.contains("Content for"));
        }

        for endpoint in [
            "/api/planets",
            "/api/planets/${encodeURIComponent(active.id)}/resources",
            "/api/planets/${encodeURIComponent(planet.id)}/buildings",
            "/api/planets/${encodeURIComponent(planet.id)}/build-quote",
            "/api/planets/${encodeURIComponent(planet.id)}/build-queue",
            "/api/planets/${encodeURIComponent(active.id)}/rename",
            "/api/account/resources",
            "/api/research/${encodeURIComponent(tech.techId)}/cost",
            "/api/research/queue",
            "/api/research/start",
            "/api/shipyard/${encodeURIComponent(planet.id)}/build-options",
            "/api/shipyard/${encodeURIComponent(planet.id)}/build-preview",
            "/api/shipyard/${encodeURIComponent(planet.id)}/queue",
            "/api/shipyard/build",
            "/api/fleet/send",
            "/api/galaxy/",
        ] {
            assert!(
                CLIENT_JS.contains(endpoint),
                "missing UI contract {endpoint}"
            );
        }
        let ship_catalog = CLIENT_JS
            .split("const SHIP_CATALOG = [")
            .nth(1)
            .and_then(|catalog| catalog.split("].map").next())
            .expect("ship completeness index");
        assert_eq!(ship_catalog.matches("['").count(), 14);
        for contract in [
            "catalog.map((building)",
            "levels.map((tech)",
            "SHIP_CATALOG.map((ship)",
            "data-countdown",
            "storageCap",
            "deuteriumGrossPerHour",
            "fusionFuelPerHour",
            "productionFactor",
            "aria-live=\"polite\"",
            "The durable repository permits one active construction order",
        ] {
            assert!(
                CLIENT_JS.contains(contract),
                "missing UI behavior {contract}"
            );
        }
    }
}
