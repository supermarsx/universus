use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use platform_db::StaffError;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Serialize)]
pub struct ErrorEnvelope {
    pub status: &'static str,
    pub error: &'static str,
    /// Why, in plain words, where the code alone does not say it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<&'static str>,
}

pub fn error(status: StatusCode, error: &'static str) -> Response {
    (
        status,
        Json(ErrorEnvelope {
            status: "error",
            error,
            message: (error == game_antiabuse::NEEDS_CONFIRMATION)
                .then_some(game_antiabuse::NEEDS_CONFIRMATION_REASON),
        }),
    )
        .into_response()
}

pub fn ok(data: Value) -> Response {
    Json(json!({"status": "ok", "data": data})).into_response()
}

/// Answers with the status and code of a refused staff action. The cause of an
/// outage goes to the log only.
pub fn staff_error(refused: StaffError) -> Response {
    if let StaffError::Database(cause) = &refused {
        tracing::error!(%cause, "admin request failed");
    }
    error(
        StatusCode::from_u16(refused.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        refused.code(),
    )
}

/// Handler for a route whose real implementation does not exist yet. It says
/// so instead of reporting success for work that was not done.
pub async fn not_implemented() -> Response {
    error(StatusCode::NOT_IMPLEMENTED, "not_implemented")
}
