//! The HTTP surface: a public read-only CDN origin and a bearer-protected
//! admin API, built as two routers that share nothing but the gateway.

pub mod admin;
mod error;
pub mod public;

use std::sync::Arc;

use axum::http::{header, HeaderValue, Method};
use axum::Router;
use tower_http::cors::{Any, CorsLayer};

pub use admin::AdminAuth;
pub use error::ApiError;

use crate::gateway::Gateway;

#[derive(Clone)]
pub struct AppState {
    pub gateway: Arc<Gateway>,
    pub auth: Arc<AdminAuth>,
    /// Fault injection for the in-process mock upstream; demo mode only.
    #[cfg(feature = "demo")]
    pub demo_upstream: Option<Arc<crate::upstream::mock::MockControl>>,
}

/// The whole application. `cors_origins` are the origins allowed to call the
/// admin API from a browser (the Ops Console).
pub fn router(state: AppState, cors_origins: &[String]) -> Router {
    let admin_cors = CorsLayer::new()
        .allow_origin(cors_origins.iter().filter_map(|origin| HeaderValue::from_str(origin).ok()).collect::<Vec<_>>())
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]);
    // Published artifacts are public data; any page may read them.
    let public_cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::HEAD])
        .allow_headers([header::IF_NONE_MATCH])
        // `Date` and `Age` are how a client measures its clock against the gateway's.
        .expose_headers([header::ETAG, header::CACHE_CONTROL, header::DATE, header::AGE]);

    Router::new()
        .merge(public::router().layer(public_cors))
        .nest("/api/admin", admin::router(state.clone()).layer(admin_cors))
        .fallback(|| async { ApiError::not_found("no such route") })
        .with_state(state)
}
