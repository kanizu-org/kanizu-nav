//! The public surface: a health probe and the CDN artifacts.
//!
//! Every route is a `GET` of a static object. There is no route that accepts
//! a body, a query or a position: a client computes its routes on the device
//! and has nothing to send here (ADR-04, ADR-05).

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;

use super::{ApiError, AppState};
use crate::store::ArtifactKey;

/// `(method, path)` of everything reachable without a token.
pub const ROUTES: [&str; 12] = [
    "/healthz",
    "/cdn/catalog.json",
    "/cdn/stations/{station_id}/directory.json",
    "/cdn/stations/{station_id}/overlay.json",
    "/cdn/packages/{file}",
    "/cdn/world/index.json",
    "/cdn/world/base/{sha256}",
    "/cdn/world/tiles/{sha256}",
    "/cdn/transit/index.json",
    "/cdn/transit/calibration/{file}",
    "/cdn/transit/network/{railway}/{file}",
    "/cdn/transit/live/{file}",
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route(ROUTES[0], get(healthz))
        .route(ROUTES[1], get(catalog))
        .route(ROUTES[2], get(directory))
        .route(ROUTES[3], get(overlay))
        .route(ROUTES[4], get(package))
        .route(ROUTES[5], get(world_index))
        .route(ROUTES[6], get(world_base))
        .route(ROUTES[7], get(world_tile))
        .route(ROUTES[8], get(transit_index))
        .route(ROUTES[9], get(transit_calibration))
        .route(ROUTES[10], get(transit_network))
        .route(ROUTES[11], get(transit_live))
}

async fn healthz(State(state): State<AppState>) -> impl IntoResponse {
    // Liveness plus the one thing an operator's probe wants to know. The
    // gateway is healthy while degraded: that is the point of it.
    ([(header::CACHE_CONTROL, "no-store")], Json(json!({ "status": "ok", "upstream": state.gateway.overall_upstream_status() })))
}

/// `If-None-Match` lists entity tags; `*` matches anything.
fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').map(|tag| tag.trim().trim_start_matches("W/")).any(|tag| tag == "*" || tag == etag))
}

async fn serve(state: &AppState, key: Option<ArtifactKey>, headers: &HeaderMap) -> Response {
    let Some(key) = key.filter(|key| state.gateway.serves(key)) else {
        return ApiError::not_found("no such artifact").into_response();
    };
    let artifact = match state.gateway.store().get(&key).await {
        Ok(Some(artifact)) => artifact,
        Ok(None) => return ApiError::not_found("no such artifact").into_response(),
        Err(error) => {
            tracing::error!(%error, path = key.path(), "snapshot store read failed");
            return ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "the gateway could not read the artifact").into_response();
        }
    };
    let caching = [
        (header::CACHE_CONTROL, HeaderValue::from_static(key.cache_control())),
        (header::ETAG, HeaderValue::from_str(&artifact.etag).unwrap_or_else(|_| HeaderValue::from_static("\"\""))),
    ];
    if matches_etag(headers, &artifact.etag) {
        return (StatusCode::NOT_MODIFIED, caching).into_response();
    }
    (caching, [(header::CONTENT_TYPE, key.content_type()), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], artifact.bytes).into_response()
}

async fn catalog(State(state): State<AppState>, headers: HeaderMap) -> Response {
    serve(&state, Some(ArtifactKey::Catalog), &headers).await
}

async fn directory(State(state): State<AppState>, Path(station_id): Path<String>, headers: HeaderMap) -> Response {
    serve(&state, ArtifactKey::directory(&station_id), &headers).await
}

async fn overlay(State(state): State<AppState>, Path(station_id): Path<String>, headers: HeaderMap) -> Response {
    serve(&state, ArtifactKey::overlay(&station_id), &headers).await
}

async fn package(State(state): State<AppState>, Path(file): Path<String>, headers: HeaderMap) -> Response {
    serve(&state, file.strip_suffix(".knznav").and_then(ArtifactKey::package), &headers).await
}

async fn world_index(State(state): State<AppState>, headers: HeaderMap) -> Response {
    serve(&state, Some(ArtifactKey::WorldIndex), &headers).await
}

async fn world_base(State(state): State<AppState>, Path(sha256): Path<String>, headers: HeaderMap) -> Response {
    serve(&state, ArtifactKey::world_base(&sha256), &headers).await
}

async fn world_tile(State(state): State<AppState>, Path(sha256): Path<String>, headers: HeaderMap) -> Response {
    serve(&state, ArtifactKey::world_tile(&sha256), &headers).await
}

async fn transit_index(State(state): State<AppState>, headers: HeaderMap) -> Response {
    serve(&state, Some(ArtifactKey::TransitIndex), &headers).await
}

async fn transit_calibration(State(state): State<AppState>, Path(file): Path<String>, headers: HeaderMap) -> Response {
    serve(&state, file.strip_suffix(".json").and_then(ArtifactKey::transit_calibration), &headers).await
}

async fn transit_network(State(state): State<AppState>, Path((railway, file)): Path<(String, String)>, headers: HeaderMap) -> Response {
    serve(&state, file.strip_suffix(".json").and_then(|date| ArtifactKey::transit_network(&railway, date)), &headers).await
}

async fn transit_live(State(state): State<AppState>, Path(file): Path<String>, headers: HeaderMap) -> Response {
    serve(&state, file.strip_suffix(".json").and_then(ArtifactKey::transit_live), &headers).await
}
