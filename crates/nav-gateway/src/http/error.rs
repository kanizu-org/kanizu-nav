//! One JSON error shape for every route: `{ "error": { "code", "message" } }`.
//!
//! Messages are written by this crate. Nothing an upstream said, and no
//! storage-backend detail, is ever copied into a response.

use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::gateway::GatewayError;

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
    /// Structured context: the alignment report behind a gate refusal, or the faces a calibration was refused for.
    detail: Option<Value>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), detail: None }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", "a valid bearer token is required")
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(detail) = self.detail {
            error["detail"] = detail;
        }
        let mut response = (self.status, Json(json!({ "error": error }))).into_response();
        if self.status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(header::WWW_AUTHENTICATE, header::HeaderValue::from_static("Bearer"));
        }
        response
    }
}

impl From<GatewayError> for ApiError {
    fn from(error: GatewayError) -> Self {
        let status = match &error {
            GatewayError::UnknownStation(_) | GatewayError::UnknownOverride(_) | GatewayError::UnknownCalibration => StatusCode::NOT_FOUND,
            GatewayError::Invalid(_)
            | GatewayError::Package(_)
            | GatewayError::AlignmentGate(_)
            | GatewayError::WorldIndex(_)
            | GatewayError::UnknownPackage(_)
            | GatewayError::Calibration(_) => StatusCode::UNPROCESSABLE_ENTITY,
            GatewayError::NoPackage(_)
            | GatewayError::NoAlignment(_)
            | GatewayError::NotPublished(_)
            | GatewayError::Overtaken(_)
            | GatewayError::StaleCalibration(_)
            | GatewayError::CalibrationNotPublished => StatusCode::CONFLICT,
            GatewayError::NoUpstreamData(_) => StatusCode::SERVICE_UNAVAILABLE,
            GatewayError::Repo(_) | GatewayError::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let code = error.code();
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            // The cause goes to the log; the caller learns only that it was ours.
            tracing::error!(%error, "request failed");
            return Self::new(status, code, "the gateway could not complete the request");
        }
        let message = error.to_string();
        let detail = match error {
            GatewayError::AlignmentGate(report) => serde_json::to_value(report).ok().map(|report| json!({ "report": report })),
            GatewayError::Calibration(refusal) => refusal.detail(),
            _ => None,
        };
        Self { status, code, message, detail }
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        Self::new(rejection.status(), "invalid_request", rejection.body_text())
    }
}

impl From<PathRejection> for ApiError {
    fn from(rejection: PathRejection) -> Self {
        Self::new(rejection.status(), "invalid_request", rejection.body_text())
    }
}

impl From<QueryRejection> for ApiError {
    fn from(rejection: QueryRejection) -> Self {
        Self::new(rejection.status(), "invalid_request", rejection.body_text())
    }
}
