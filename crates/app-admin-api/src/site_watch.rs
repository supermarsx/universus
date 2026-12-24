//! Asks both sites whether they are ready. The site for players has no figures of its
//! own behind a proxy in a container, and nobody else would tell that it stopped.

use std::time::Duration;

use platform_observability::metrics::Gauge;

/// Name of the site and the setting with its address inside the installation.
const SITES: [(&str, &str); 2] = [
    ("player", "PLAYER_SITE_INTERNAL_URL"),
    ("admin", "ADMIN_SITE_INTERNAL_URL"),
];
const EVERY: Duration = Duration::from_secs(30);
/// The player site itself waits two seconds for the gateway.
const LIMIT: Duration = Duration::from_secs(5);

static READY: Gauge = Gauge::new(
    "universus_site_ready",
    "1 if the site answers that it is ready. Absent if its address is not set",
    &["site"],
);

/// Without an address a site is not asked, for example in development.
pub fn start() -> Result<(), String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(LIMIT)
        .build()
        .map_err(|error| format!("the sites cannot be asked: {error}"))?;
    for (site, setting) in SITES {
        let address = std::env::var(setting).unwrap_or_default();
        if address.trim().is_empty() {
            continue;
        }
        let page = format!("{}/ready", address.trim().trim_end_matches('/'));
        reqwest::Url::parse(&page).map_err(|error| format!("{setting}: {error}"))?;
        tokio::spawn(watch(client.clone(), site, page));
    }
    Ok(())
}

async fn watch(client: reqwest::Client, site: &'static str, page: String) {
    let mut known = None;
    loop {
        let ready = is_ready(&client, &page).await;
        READY.set(&[site], f64::from(u8::from(ready)));
        if known.replace(ready) != Some(ready) {
            tracing::info!(site, ready, "whether the site is ready");
        }
        tokio::time::sleep(EVERY).await;
    }
}

async fn is_ready(client: &reqwest::Client, page: &str) -> bool {
    match client.get(page).send().await {
        Ok(answer) => answer.status().is_success(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{StatusCode, Uri};
    use axum::response::{IntoResponse, Redirect};
    use axum::Router;

    #[tokio::test]
    async fn only_a_site_that_says_so_is_ready() {
        let app = Router::new().fallback(|asked: Uri| async move {
            match asked.path() {
                "/good/ready" => StatusCode::OK.into_response(),
                "/elsewhere/ready" => Redirect::to("/good/ready").into_response(),
                _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = axum::Server::from_tcp(listener)
            .unwrap()
            .serve(app.into_make_service());
        let server = tokio::spawn(async move { server.await.unwrap() });
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(LIMIT)
            .build()
            .unwrap();
        let ask = |path: &str| format!("http://127.0.0.1:{port}/{path}/ready");
        assert!(is_ready(&client, &ask("good")).await);
        assert!(!is_ready(&client, &ask("bad")).await);
        assert!(!is_ready(&client, &ask("elsewhere")).await);
        server.abort();
        let _ = server.await;
        // A client without open connections, as after a stop of the site.
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        assert!(!is_ready(&client, &ask("good")).await);
    }
}
