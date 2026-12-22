//! HTTP helper server; the routes are in `backend_core::http`.

use std::net::SocketAddr;

use backend_core::http::build_app;

#[tokio::main]
async fn main() {
    let helper_token = std::env::var("CORE_HTTP_HELPER_TOKEN").ok();
    let app = build_app(helper_token);

    let bind_addr =
        std::env::var("CORE_HTTP_BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:50052".to_string());
    let addr: SocketAddr = match bind_addr.parse() {
        Ok(value) => value,
        Err(err) => {
            eprintln!("invalid CORE_HTTP_BIND_ADDR '{}': {}", bind_addr, err);
            std::process::exit(1);
        }
    };

    println!("backend-core-http listening on {}", addr);
    if let Err(err) = axum::Server::bind(&addr)
        .serve(app.into_make_service())
        .await
    {
        eprintln!("backend-core-http server error: {}", err);
        std::process::exit(1);
    }
}
