//! Where an AI agent connects. It has a key of its own, which opens nothing else.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse as _, Response};
use axum::routing::Router;

use crate::Server;
use crate::api::ApiError;

pub const PATH: &str = "/mcp";

pub fn router(server: &Arc<Server>) -> Router<Arc<Server>> {
    Router::new()
        .route_service(PATH, otonari_mcp::http(server.engine.clone()))
        .route_layer(from_fn_with_state(server.clone(), check))
}

async fn check(State(server): State<Arc<Server>>, request: Request, next: Next) -> Response {
    if !server.sessions.has_agent() {
        let error = "There is no way in for AI agents. The settings can open one".to_owned();
        return ApiError(StatusCode::NOT_FOUND, error).into_response();
    }
    if key(request.headers()).is_some_and(|key| server.sessions.is_agent(key)) {
        return next.run(request).await;
    }
    let error = "That is not the key for AI agents".to_owned();
    let scheme = HeaderValue::from_static("Bearer");
    let error = ApiError(StatusCode::UNAUTHORIZED, error);
    ([(WWW_AUTHENTICATE, scheme)], error).into_response()
}

fn key(headers: &HeaderMap) -> Option<&str> {
    let (scheme, key) = headers.get(AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    scheme.eq_ignore_ascii_case("Bearer").then(|| key.trim())
}
