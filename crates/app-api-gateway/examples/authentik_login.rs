//! Signs in at a real authentik through the real site and gateway programs.
//! `scripts/test/authentik/run.sh` starts authentik with invented accounts and
//! then runs this.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::process::{Child, Command};
use std::time::Duration;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::providers::SignInProviders;
use app_api_gateway::routes::build_router_with_providers;
use platform_testkit::{sign_up_body, TestDatabase};
use reqwest::{Method, Response, Url};
use serde_json::{json, Value};

/// A browser: cookies by host and port, and no redirect followed unseen.
struct Browser {
    http: reqwest::Client,
    cookies: BTreeMap<String, BTreeMap<String, String>>,
    site: String,
}

struct Page {
    status: u16,
    location: Option<Url>,
    body: Value,
}

impl Browser {
    fn new(site: &str) -> Self {
        Self {
            http: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(40))
                .build()
                .unwrap(),
            cookies: BTreeMap::new(),
            site: site.to_string(),
        }
    }

    async fn send(&mut self, method: Method, url: &str, body: Option<Value>) -> Page {
        let url = Url::parse(url).unwrap();
        let place = url.origin().ascii_serialization();
        let jar = self.cookies.entry(place.clone()).or_default();
        let cookies: Vec<_> = jar
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let mut request = self
            .http
            .request(method, url.clone())
            .header("cookie", cookies.join("; "))
            .header("origin", &place)
            .header("referer", format!("{place}/"));
        if let Some(token) = jar.get("authentik_csrf") {
            request = request.header("x-authentik-csrf", token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response: Response = request.send().await.unwrap();
        for value in response.headers().get_all("set-cookie") {
            let value = value.to_str().unwrap();
            let (name, content) = value.split(';').next().unwrap().split_once('=').unwrap();
            if value.contains("Max-Age=0") {
                jar.remove(name);
            } else {
                jar.insert(name.to_string(), content.trim_matches('"').to_string());
            }
        }
        let location = response
            .headers()
            .get("location")
            .map(|location| url.join(location.to_str().unwrap()).unwrap());
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        Page {
            status,
            location,
            body: serde_json::from_str(&text).unwrap_or(Value::Null),
        }
    }

    /// A request of the site's own scripts.
    async fn api(&mut self, method: Method, path: &str, body: Value) -> Page {
        let url = format!("{}/game-api{path}", self.site);
        self.send(method, &url, Some(body)).await
    }

    /// Presses the button, signs in at authentik as this person and stops at the
    /// address on the site that authentik sends the browser to.
    async fn return_address(&mut self, person: &str, password: &str) -> Url {
        let body = json!({"provider": "authentik", "next": "/fleet"});
        let started = self.api(Method::POST, "/api/auth/oauth/start", body).await;
        assert_eq!(started.status, 200, "{}", started.body);
        let mut url = Url::parse(started.body["data"]["url"].as_str().unwrap()).unwrap();
        for _ in 0..20 {
            if url.as_str().starts_with(&self.site) {
                return url;
            }
            let flow = url
                .path()
                .strip_prefix("/if/flow/")
                .map(|rest| rest.trim_matches('/').to_string());
            url = match flow {
                Some(flow) => self.run_flow(&url, &flow, person, password).await,
                None => {
                    let page = self.send(Method::GET, url.as_str(), None).await;
                    page.location
                        .unwrap_or_else(|| panic!("{url} answered {}", page.status))
                }
            };
        }
        panic!("authentik does not lead back, last to {url}");
    }

    /// What the pages of authentik do with its flow API.
    async fn run_flow(&mut self, page: &Url, flow: &str, person: &str, password: &str) -> Url {
        let mut executor = page
            .join(&format!("/api/v3/flows/executor/{flow}/"))
            .unwrap();
        executor
            .query_pairs_mut()
            .append_pair("query", page.query().unwrap_or_default());
        let mut answer = None;
        let mut redirects = 0;
        for _ in 0..10 {
            let method = if answer.is_some() {
                Method::POST
            } else {
                Method::GET
            };
            let mut step = self.send(method, executor.as_str(), answer.take()).await;
            while let Some(next) = step.location.take() {
                if !next.path().starts_with("/api/v3/flows/executor/") {
                    return next;
                }
                redirects += 1;
                assert!(redirects < 20, "the flow {flow} redirects without end");
                step = self.send(Method::GET, next.as_str(), None).await;
            }
            let component = step.body["component"].as_str().unwrap_or_default();
            answer = Some(match component {
                "ak-stage-identification" => json!({"component": component, "uid_field": person}),
                "ak-stage-password" => json!({"component": component, "password": password}),
                "xak-flow-redirect" => {
                    return page.join(step.body["to"].as_str().unwrap()).unwrap()
                }
                _ => panic!(
                    "authentik asks for something new: {} {}",
                    step.status, step.body
                ),
            });
        }
        panic!("the flow {flow} does not end");
    }

    async fn sign_in(&mut self, person: &str, password: &str) -> String {
        let back = self.return_address(person, password).await;
        self.arrive(&back).await
    }

    /// Opens the return address; gives the page the site leads on to.
    async fn arrive(&mut self, back: &Url) -> String {
        let page = self.send(Method::GET, back.as_str(), None).await;
        assert_eq!(page.status, 303);
        let location = page.location.unwrap();
        assert!(location.as_str().starts_with(&self.site), "{location}");
        location.as_str()[self.site.len()..].to_string()
    }
}

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        // It may have ended by itself.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn setting(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("run scripts/test/authentik/run.sh ({name})"))
}

fn proved(text: &str) {
    println!("ok  {text}");
}

#[tokio::main]
async fn main() {
    let password = setting("ID2_PASSWORD");
    let site = format!("http://localhost:{}", setting("ID2_SITE_PORT"));
    let issuer = format!(
        "http://127.0.0.1:{}/application/o/universus-test/",
        setting("ID2_AUTHENTIK_PORT")
    );
    for (name, value) in [
        ("UNIVERSUS_ENV", "test"),
        ("JWT_SECRET", "authentik-test-only-secret"),
        ("AUTH_ALLOW_LEGACY_HS256", "true"),
        ("PUBLIC_SITE_URL", &site),
        ("OAUTH_AUTHENTIK_ISSUER", &issuer),
        ("OAUTH_AUTHENTIK_CLIENT_ID", "universus-test"),
        (
            "OAUTH_AUTHENTIK_CLIENT_SECRET",
            &setting("ID2_CLIENT_SECRET"),
        ),
        ("OAUTH_AUTHENTIK_ALLOW_PRIVATE_ADDRESSES", "true"),
        ("OAUTH_AUTHENTIK_ROLE_MAP", "universus-moderators=mod"),
    ] {
        std::env::set_var(name, value);
    }
    // Shows why the gateway refuses, which the browser is not told.
    platform_observability::init("authentik-login");
    let db = TestDatabase::create().await;
    let database = db.database();
    let app = build_router_with_providers(
        "authentik-login",
        Some(database.clone()),
        AccountRepository::from_environment(Some(database)),
        SignInProviders::from_environment().expect("provider settings"),
    );
    let gateway = axum::Server::bind(&SocketAddr::from(([127, 0, 0, 1], 0)))
        .serve(app.into_make_service_with_connect_info::<SocketAddr>());
    let gateway_address = format!("http://{}", gateway.local_addr());
    tokio::spawn(gateway);

    let programs = std::env::current_exe().unwrap();
    let programs = programs.parent().unwrap().parent().unwrap();
    let _site_program = Program(
        Command::new(programs.join(format!("app-web-frontend{}", std::env::consts::EXE_SUFFIX)))
            .env("API_GATEWAY_URL", gateway_address)
            .env("PORT", setting("ID2_SITE_PORT"))
            .env("COOKIE_SECURE", "false")
            .spawn()
            .expect("start the site"),
    );
    let mut alice = Browser::new(&site);
    for attempt in 0.. {
        let ready = alice.http.get(format!("{site}/ready")).send().await;
        if ready.is_ok_and(|answer| answer.status().is_success()) {
            break;
        }
        assert!(attempt < 100, "the site does not become ready");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let body = sign_up_body("Alice", "alice@example.test", "CorrectHorse1");
    let page = alice.api(Method::POST, "/api/auth/register", body).await;
    assert_eq!(page.status, 200, "{}", page.body);
    let sql = db.client().await;

    let mut nova = Browser::new(&site);
    assert_eq!(nova.sign_in("nova", &password).await, "/oauth/register");
    let pending = nova
        .send(
            Method::GET,
            &format!("{site}/game-api/api/auth/oauth/pending"),
            None,
        )
        .await;
    assert_eq!(pending.body["data"]["email"], "nova@example.test");
    // The default of authentik since 2025.10.
    assert_eq!(pending.body["data"]["emailVerified"], false);
    let mut body = sign_up_body("Nova", "nova@example.test", "");
    body.as_object_mut().unwrap().remove("password");
    let path = "/api/auth/oauth/register";
    let page = nova.api(Method::POST, path, body.clone()).await;
    assert_eq!(page.status, 200, "{}", page.body);
    let id = page.body["data"]["user"]["id"].clone();
    let play = format!("{site}/game-api/api/account/resources");
    assert_eq!(nova.send(Method::GET, &play, None).await.status, 200);
    proved("a new player signs up through authentik and plays");

    let mut again = Browser::new(&site);
    assert_eq!(again.sign_in("nova", &password).await, "/fleet");
    let me = format!("{site}/game-api/api/users/me");
    let me = again.send(Method::GET, &me, None).await;
    assert!(me.body.to_string().contains("Nova"), "{}", me.body);
    proved("the same person comes back to the same account and page");

    let roles = sql
        .query(
            "SELECT roles.name::TEXT FROM staff_role_grants
             JOIN roles ON roles.id = role_id
             WHERE provider = 'authentik' AND user_id::TEXT = $1",
            &[&id.as_str().unwrap()],
        )
        .await
        .unwrap();
    assert_eq!(roles.len(), 1);
    assert_eq!(roles[0].get::<_, String>(0), "mod");
    proved("the group universus-moderators gives the role mod and nothing else");

    let mut mallory = Browser::new(&site);
    assert_eq!(
        mallory.sign_in("mallory", &password).await,
        "/oauth/register"
    );
    body["username"] = json!("Mallory");
    body["email"] = json!("alice@example.test");
    let page = mallory.api(Method::POST, path, body).await;
    assert_eq!(
        (page.status, &page.body["code"]),
        (409, &json!("account_exists"))
    );
    proved("somebody with Alice's address at authentik does not get her account");

    let mut victim = Browser::new(&site);
    let back = victim.return_address("nova", &password).await;
    let mut changed = back.clone();
    let query = back.query().unwrap().replace("state=", "state=x");
    changed.set_query(Some(&query));
    let expired = "/login?problem=sign_in_expired";
    assert_eq!(victim.arrive(&changed).await, expired);
    assert_eq!(Browser::new(&site).arrive(&back).await, expired);
    assert_eq!(victim.arrive(&back).await, "/fleet");
    // Now signed in, so problems are shown under account security.
    let replayed = "/account/security?problem=sign_in_expired";
    assert_eq!(victim.arrive(&back).await, replayed);
    proved("another state, another browser and a second use are refused");
    println!("authentik login: all proved");
}
