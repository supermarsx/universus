//! Loopback-only, one colony per save directory. No remote services or credentials.
#![forbid(unsafe_code)]
mod game;
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, Request, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use game::Colony;
use serde::Deserialize;
use serde_json::Value;
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
type Shared = Arc<Mutex<Store>>;
struct Store {
    path: PathBuf,
    colony: Colony,
    _lock: File,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn save(path: &Path, c: &Colony) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    let mut f = File::create(&temp)?;
    f.write_all(&serde_json::to_vec_pretty(c)?)?;
    f.sync_all()?;
    drop(f);
    fs::rename(temp, path)
}
fn load(root: &Path, init_only: bool) -> Result<Store, String> {
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let lock = File::create(root.join("server.lock")).map_err(|e| e.to_string())?;
    lock.try_lock()
        .map_err(|_| "This save is already open or the folder does not support locking.")?;
    let path = root.join("colony.json");
    let colony: Colony = match fs::read(&path) {
        Ok(_) if init_only => return Err("Save already exists. Use a new directory.".into()),
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|e| format!("Invalid colony.json: {e}"))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let c = Colony::new(now());
            save(&path, &c).map_err(|e| e.to_string())?;
            c
        }
        Err(e) => return Err(e.to_string()),
    };
    colony.validate()?;
    Ok(Store {
        path,
        colony,
        _lock: lock,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    revision: u64,
    key: String,
}
fn snapshot(store: &Shared, cmd: Option<Action>) -> Result<Json<Value>, (StatusCode, String)> {
    let mut guard = store.lock().map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Restart the server.".into(),
        )
    })?;
    let mut c = guard.colony.clone();
    c.advance(now());
    if let Some(cmd) = cmd {
        if cmd.revision != c.revision {
            return Err((
                StatusCode::CONFLICT,
                "Colony updated. Review the current order.".into(),
            ));
        }
        let result = if cmd.key == "cancel" {
            c.cancel()
        } else {
            c.order(&cmd.key)
        };
        result.map_err(|e| (StatusCode::CONFLICT, e))?;
        c.validate().map_err(|e| (StatusCode::CONFLICT, e))?;
    }
    if c.revision != guard.colony.revision {
        save(&guard.path, &c).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not save. Check disk space and permissions.".into(),
            )
        })?;
    }
    guard.colony = c;
    Ok(Json(guard.colony.view()))
}

static DEMO: &[(&str, &str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/demo.rs"));
async fn files(uri: axum::http::Uri) -> Response {
    let Some(name) = uri.path().strip_prefix("/demo/") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let name = if name.ends_with('/') || name.is_empty() {
        format!("{name}index.html")
    } else {
        name.to_string()
    };
    match DEMO.iter().find(|f| f.0 == name) {
        Some((_, mime, buf)) => ([(header::CONTENT_TYPE, *mime)], *buf).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn guard<B>(State(host): State<String>, req: Request<B>, next: Next<B>) -> Response {
    let h = req.headers();
    let origin = format!("http://{host}");
    if h.get(header::HOST).and_then(|v| v.to_str().ok()) != Some(&host)
        || h.get(header::ORIGIN).is_some_and(|v| v != origin.as_str())
        || (req.method() == "POST" && h.get("x-universus-local").is_none_or(|v| v != "1"))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let demo = req.uri().path().starts_with("/demo/");
    let mut res = next.run(req).await;
    res.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    res.headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    let policy = if demo {
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'none'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'"
    } else {
        "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'"
    };
    res.headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, policy.parse().unwrap());
    res
}
const HELP: &str = "universus-local [init|serve] [--data DIRECTORY] [--port PORT]
Run a single-player colony with a JSON save. Default: serve, ./universus-data, 127.0.0.1:8787.
init creates a new save without starting HTTP. serve also initializes missing saves.
Use separate directories and ports for separate worlds. Stop with Ctrl+C.";
async fn run() -> Result<(), String> {
    let mut port = 8787u16;
    let mut root = PathBuf::from("universus-data");
    let mut init = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" | "help" => {
                println!("{HELP}");
                return Ok(());
            }
            "--version" => {
                println!("universus-local {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--port" => {
                port = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .filter(|p| *p > 0)
                    .ok_or("Expected --port 1..65535")?
            }
            "--data" => root = PathBuf::from(args.next().ok_or("Expected a save directory")?),
            "init" => init = true,
            "serve" => init = false,
            _ => return Err(format!("Unknown option {arg}\n{HELP}")),
        }
    }
    let store = load(&root, init)?;
    println!("Save: {}", store.path.display());
    if init {
        return Ok(());
    }
    let host = format!("127.0.0.1:{port}");
    let router = Router::new()
        .route(
            "/",
            get(|| async {
                Html(include_str!("index.html").replace(
                    "@demos",
                    if DEMO.is_empty() {
                        ""
                    } else {
                        r#"<a href="/demo/">Player demo</a><a href="/demo/admin/">Admin demo</a>"#
                    },
                ))
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("app.js"),
                )
            }),
        )
        .route(
            "/app.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("app.css"),
                )
            }),
        )
        .route(
            "/sky.webp",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/webp")],
                    &include_bytes!("../../app-web-frontend/static/art/first-light.webp")[..],
                )
            }),
        )
        .route(
            "/grain.webp",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/webp")],
                    &include_bytes!("../../app-web-frontend/static/art/brushed-metal.webp")[..],
                )
            }),
        )
        .route(
            "/api/state",
            get(|State(store): State<Shared>| async move { snapshot(&store, None) }),
        )
        .route(
            "/api/order",
            post(
                |State(store): State<Shared>, Json(cmd): Json<Action>| async move {
                    snapshot(&store, Some(cmd))
                },
            ),
        )
        .fallback(files)
        .layer(DefaultBodyLimit::max(2048))
        .layer(middleware::from_fn_with_state(host.clone(), guard))
        .with_state(Arc::new(Mutex::new(store)));
    let server =
        axum::Server::try_bind(&([127, 0, 0, 1], port).into()).map_err(|e| e.to_string())?;
    println!("Open http://{host}/   Stop with Ctrl+C.");
    server
        .serve(router.into_make_service())
        .await
        .map_err(|e| e.to_string())
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("{err}");
        std::process::exit(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_tours_have_both_entry_points() {
        if option_env!("UNIVERSUS_EMBED_DEMO") == Some("1") {
            for path in ["index.html", "admin/index.html"] {
                let (_, mime, content) = DEMO.iter().find(|f| f.0 == path).unwrap();
                assert!(mime.starts_with("text/html"));
                assert!(std::str::from_utf8(content).unwrap().contains("tour.js"));
            }
        }
    }
    #[test]
    fn exclusive_save_and_durable_order() {
        let root = env::temp_dir().join(format!(
            "universus-local-test-{}-{}",
            std::process::id(),
            now()
        ));
        fs::create_dir(&root).unwrap();
        {
            let s = Arc::new(Mutex::new(load(&root, true).unwrap()));
            assert!(load(&root, false).is_err());
            let action = || {
                Some(Action {
                    key: "metal_mine".into(),
                    revision: 0,
                })
            };
            let _ = snapshot(&s, action()).unwrap();
            assert!(snapshot(&s, action()).is_err());
        }
        assert!(load(&root, true).is_err());
        assert_eq!(load(&root, false).unwrap().colony.revision, 1);
        fs::remove_dir_all(root).unwrap();
    }
}
