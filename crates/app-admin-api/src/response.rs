use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;

#[derive(Serialize)]
pub struct ErrorEnvelope {
    pub status: &'static str,
    pub error: &'static str,
}

pub fn error(status: StatusCode, error: &'static str) -> Response {
    (
        status,
        Json(ErrorEnvelope {
            status: "error",
            error,
        }),
    )
        .into_response()
}

/// Handler for a route whose real implementation does not exist yet. It says
/// so instead of reporting success for work that was not done.
pub async fn not_implemented() -> Response {
    error(StatusCode::NOT_IMPLEMENTED, "not_implemented")
}
