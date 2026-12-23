use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use platform_errors::AppError;
use serde::Serialize;

use crate::refusals;
use crate::request_counts::Malformed;

#[derive(Serialize)]
pub struct SuccessResponse<T> {
    success: bool,
    data: T,
}

#[derive(Serialize)]
struct ErrorResponse {
    success: bool,
    error: String,
}

/// A refusal in the `Err` position. Boxed, because a `Response` would make
/// every such `Result` large.
pub struct Rejection(Box<Response>);

impl From<Response> for Rejection {
    fn from(response: Response) -> Self {
        Self(Box::new(response))
    }
}

impl IntoResponse for Rejection {
    fn into_response(self) -> Response {
        *self.0
    }
}

pub fn success<T: Serialize>(data: T) -> Response {
    (
        StatusCode::OK,
        Json(SuccessResponse {
            success: true,
            data,
        }),
    )
        .into_response()
}

pub fn bad_request(message: &str) -> Response {
    app_error_response(AppError::bad_request(message))
}

pub fn unauthorized(message: &str) -> Response {
    app_error_response(AppError::unauthorized(message))
}

pub fn not_found(message: &str) -> Response {
    app_error_response(AppError::not_found(message))
}

pub fn internal_error(message: &str) -> Response {
    app_error_response(AppError::internal(message))
}

pub fn conflict(message: &str) -> Response {
    app_error_response(AppError::Conflict(message.to_string()))
}

pub fn service_unavailable(message: &str) -> Response {
    app_error_response(AppError::ServiceUnavailable(message.to_string()))
}

/// For features that are not built. Never report success for them.
pub fn not_implemented(message: &str) -> Response {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(ErrorResponse {
            success: false,
            error: message.to_string(),
        }),
    )
        .into_response()
}

fn app_error_response(error: AppError) -> Response {
    let (status, message) = match error {
        AppError::BadRequest(message) => (StatusCode::BAD_REQUEST, message),
        AppError::Unauthorized(message) => (StatusCode::UNAUTHORIZED, message),
        AppError::NotFound(message) => (StatusCode::NOT_FOUND, message),
        AppError::Internal(message) => (StatusCode::INTERNAL_SERVER_ERROR, message),
        AppError::Conflict(message) => (StatusCode::CONFLICT, message),
        AppError::RateLimited(message) => (StatusCode::TOO_MANY_REQUESTS, message),
        AppError::ServiceUnavailable(message) => (StatusCode::SERVICE_UNAVAILABLE, message),
        AppError::Forbidden(message) => (StatusCode::FORBIDDEN, message),
        AppError::UnprocessableEntity(message) => (StatusCode::UNPROCESSABLE_ENTITY, message),
    };

    refused(status, &message)
}

/// A refusal with the code and the facts of its text, if the text has any.
pub fn refused(status: StatusCode, message: &str) -> Response {
    let mut body = refusals::body(message);
    if body.get("code").is_none() {
        if status == StatusCode::SERVICE_UNAVAILABLE {
            body["code"] = refusals::UNAVAILABLE.into();
        } else if status == StatusCode::INTERNAL_SERVER_ERROR {
            body["code"] = refusals::INTERNAL.into();
        }
    }
    let is_malformed = body["code"] == "invalid_request";
    let mut response = (status, Json(body)).into_response();
    if is_malformed {
        response.extensions_mut().insert(Malformed);
    }
    response
}
