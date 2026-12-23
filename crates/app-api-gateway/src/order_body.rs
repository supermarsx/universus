//! The body of an order.

use axum::extract::rejection::JsonRejection;
use axum::extract::FromRequest;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{async_trait, Json};

use crate::response::bad_request;

/// JSON as [`Json`] reads it, except that a body with the wrong contents, such
/// as a fractional or too large number of ships, is a 400 (GEN-012). Axum says
/// 422 for that.
pub(crate) struct OrderBody<T>(pub(crate) T);

#[async_trait]
impl<T, S, B> FromRequest<S, B> for OrderBody<T>
where
    Json<T>: FromRequest<S, B, Rejection = JsonRejection>,
    S: Send + Sync,
    B: Send + 'static,
{
    type Rejection = Response;

    async fn from_request(request: Request<B>, state: &S) -> Result<Self, Response> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(order)) => Ok(Self(order)),
            Err(refused) if refused.status() == StatusCode::UNPROCESSABLE_ENTITY => {
                Err(bad_request("Invalid order"))
            }
            Err(refused) => Err(refused.into_response()),
        }
    }
}
