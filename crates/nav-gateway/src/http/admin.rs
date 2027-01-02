//! The admin API behind `/api/admin`, for the Ops Console.
//!
//! Every route requires a bearer token, and the audit log records the
//! operator the token belongs to — never a name the request supplies.

use std::collections::BTreeMap;
use std::future::Future;

use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::header;
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use super::{ApiError, AppState};
use crate::config::Secret;
use crate::gateway::{GatewayError, NewOverride};
use crate::model::{AuditFilter, CalibrationId, ControlPoint, L10n};

/// Largest `.knznav` archive the upload route accepts (a mega-hub is ~15 MiB).
const MAX_PACKAGE_BYTES: usize = 256 << 20;

/// The operators allowed in, by the SHA-256 of their token.
pub struct AdminAuth {
    operators: Vec<(String, [u8; 32])>,
}

impl AdminAuth {
    pub fn new(tokens: &[(String, Secret)]) -> Self {
        Self { operators: tokens.iter().map(|(actor, token)| (actor.clone(), Sha256::digest(token.expose().as_bytes()).into())).collect() }
    }

    /// The operator a token belongs to.
    ///
    /// The presented token is hashed, and its digest is compared with every
    /// operator's in constant time: the loop never exits early, so response
    /// time says nothing about how close a guess came or which operator it
    /// was close to.
    pub fn operator(&self, token: &str) -> Option<&str> {
        let presented: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let mut found = None;
        for (actor, digest) in &self.operators {
            if bool::from(digest.ct_eq(&presented)) {
                found = Some(actor.as_str());
            }
        }
        found
    }
}

/// The authenticated operator of the current request.
#[derive(Clone)]
struct Actor(String);

async fn require_operator(State(state): State<AppState>, mut request: Request, next: Next) -> Result<Response, ApiError> {
    let token =
        request.headers().get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("Bearer ")).map(str::trim);
    let actor = token.and_then(|token| state.auth.operator(token)).ok_or_else(ApiError::unauthorized)?.to_owned();
    request.extensions_mut().insert(Actor(actor));
    Ok(next.run(request).await)
}

type Api<T> = Result<Json<T>, ApiError>;

pub fn router(state: AppState) -> Router<AppState> {
    let router = Router::new()
        .route("/session", get(session))
        .route("/catalog", get(catalog))
        .route("/audit", get(audit))
        .route("/stations", get(stations))
        .route("/stations/{station_id}", get(station))
        .route("/stations/{station_id}/package", put(ingest_package).layer(DefaultBodyLimit::max(MAX_PACKAGE_BYTES)))
        .route("/stations/{station_id}/maps", put(set_maps))
        .route("/stations/{station_id}/alignment", get(alignment).put(save_alignment))
        .route("/stations/{station_id}/alignment/test", post(test_alignment))
        .route("/stations/{station_id}/overrides", get(overrides).post(create_override))
        .route("/stations/{station_id}/overrides/{override_id}", delete(clear_override))
        .route("/stations/{station_id}/calibrations", get(calibrations).post(upload_calibration))
        .route("/stations/{station_id}/calibrations/{package_sha256}/{calibration_seq}", get(calibration))
        .route("/stations/{station_id}/calibrations/{package_sha256}/{calibration_seq}/publish", post(publish_calibration))
        .route("/stations/{station_id}/calibrations/{package_sha256}/{calibration_seq}/withdraw", post(withdraw_calibration))
        .route("/stations/{station_id}/publish", post(publish))
        .route("/stations/{station_id}/withdraw", post(withdraw));
    #[cfg(feature = "demo")]
    let router = router.route("/demo/upstream", get(demo_upstream).put(set_demo_upstream));
    router.fallback(|| async { ApiError::not_found("no such admin route") }).layer(middleware::from_fn_with_state(state, require_operator))
}

async fn session(Extension(Actor(actor)): Extension<Actor>, State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "actor": actor, "signing_key": state.gateway.public_key() }))
}

async fn catalog(State(state): State<AppState>) -> Api<Value> {
    Ok(Json(json!(state.gateway.catalog_status().await?)))
}

async fn audit(State(state): State<AppState>, filter: Result<Query<AuditFilter>, QueryRejection>) -> Api<Value> {
    Ok(Json(json!(state.gateway.audit_page(&filter?.0).await?)))
}

async fn stations(State(state): State<AppState>) -> Api<Value> {
    Ok(Json(json!({ "stations": state.gateway.rollouts().await?, "catalog": state.gateway.catalog_status().await? })))
}

async fn station(State(state): State<AppState>, Path(station_id): Path<String>) -> Api<Value> {
    Ok(Json(json!(state.gateway.station_detail(&station_id).await?)))
}

#[derive(Deserialize)]
struct PackageQuery {
    name_ja: Option<String>,
    name_en: Option<String>,
}

async fn ingest_package(
    State(state): State<AppState>,
    Extension(Actor(actor)): Extension<Actor>,
    Path(station_id): Path<String>,
    query: Result<Query<PackageQuery>, QueryRejection>,
    body: Bytes,
) -> Api<Value> {
    let PackageQuery { name_ja, name_en } = query?.0;
    let name = match (name_ja, name_en) {
        (Some(ja), Some(en)) => Some(L10n { ja, en }),
        (None, None) => None,
        _ => return Err(ApiError::bad_request("name_ja and name_en must be given together")),
    };
    Ok(Json(json!(state.gateway.ingest_package(&station_id, name, body, &actor).await?)))
}

#[derive(Deserialize)]
struct MapsBody {
    floor_map: Option<BTreeMap<String, String>>,
    fare_zone_map: Option<BTreeMap<String, String>>,
}

async fn set_maps(
    State(state): State<AppState>,
    Extension(Actor(actor)): Extension<Actor>,
    Path(station_id): Path<String>,
    body: Result<Json<MapsBody>, JsonRejection>,
) -> Api<Value> {
    let MapsBody { floor_map, fare_zone_map } = body?.0;
    Ok(Json(json!(state.gateway.set_station_maps(&station_id, floor_map, fare_zone_map, &actor).await?)))
}

async fn alignment(State(state): State<AppState>, Path(station_id): Path<String>) -> Api<Value> {
    Ok(Json(json!(state.gateway.alignment_view(&station_id).await?)))
}

#[derive(Deserialize)]
struct AlignmentBody {
    control_points: Vec<ControlPoint>,
}

async fn test_alignment(State(state): State<AppState>, Path(station_id): Path<String>, body: Result<Json<AlignmentBody>, JsonRejection>) -> Api<Value> {
    Ok(Json(json!(state.gateway.test_alignment(&station_id, &body?.0.control_points).await?)))
}

async fn save_alignment(
    State(state): State<AppState>,
    Extension(Actor(actor)): Extension<Actor>,
    Path(station_id): Path<String>,
    body: Result<Json<AlignmentBody>, JsonRejection>,
) -> Api<Value> {
    let (saved, report) = state.gateway.save_alignment(&station_id, body?.0.control_points, &actor).await?;
    Ok(Json(json!({ "saved": saved, "report": report })))
}

async fn overrides(State(state): State<AppState>, Path(station_id): Path<String>) -> Api<Value> {
    Ok(Json(json!({ "overrides": state.gateway.overrides(&station_id).await? })))
}

async fn create_override(
    State(state): State<AppState>,
    Extension(Actor(actor)): Extension<Actor>,
    Path(station_id): Path<String>,
    body: Result<Json<NewOverride>, JsonRejection>,
) -> Api<Value> {
    Ok(Json(json!(state.gateway.create_override(&station_id, body?.0, &actor).await?)))
}

async fn clear_override(
    State(state): State<AppState>,
    Extension(Actor(actor)): Extension<Actor>,
    Path((station_id, override_id)): Path<(String, String)>,
) -> Api<Value> {
    Ok(Json(json!(state.gateway.clear_override(&station_id, &override_id, &actor).await?)))
}

/// Runs `change` to its end even if the operator hangs up, which would
/// otherwise stop it between two writes.
async fn to_completion<T: Send + 'static>(change: impl Future<Output = Result<T, GatewayError>> + Send + 'static) -> Result<T, ApiError> {
    match tokio::spawn(change).await {
        Ok(outcome) => Ok(outcome?),
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}

async fn publish(State(state): State<AppState>, Extension(Actor(actor)): Extension<Actor>, Path(station_id): Path<String>) -> Api<Value> {
    Ok(Json(json!(to_completion(async move { state.gateway.publish(&station_id, &actor).await }).await?)))
}

async fn withdraw(State(state): State<AppState>, Extension(Actor(actor)): Extension<Actor>, Path(station_id): Path<String>) -> Api<Value> {
    Ok(Json(json!(to_completion(async move { state.gateway.withdraw(&station_id, &actor).await }).await?)))
}

async fn calibrations(State(state): State<AppState>, Path(station_id): Path<String>) -> Api<Value> {
    Ok(Json(json!({ "calibrations": state.gateway.calibrations(&station_id).await? })))
}

/// Takes the document as it is, not through `Json`: its check reports what is wrong with it.
async fn upload_calibration(
    State(state): State<AppState>,
    Extension(Actor(actor)): Extension<Actor>,
    Path(station_id): Path<String>,
    body: Bytes,
) -> Api<Value> {
    Ok(Json(json!(to_completion(async move { state.gateway.upload_calibration(&station_id, &body, &actor).await }).await?)))
}

async fn calibration(State(state): State<AppState>, id: Result<Path<CalibrationId>, PathRejection>) -> Api<Value> {
    Ok(Json(json!(state.gateway.calibration_review(&id?.0).await?)))
}

async fn publish_calibration(
    State(state): State<AppState>,
    Extension(Actor(actor)): Extension<Actor>,
    id: Result<Path<CalibrationId>, PathRejection>,
) -> Api<Value> {
    let id = id?.0;
    Ok(Json(json!(to_completion(async move { state.gateway.publish_calibration(&id, &actor).await }).await?)))
}

async fn withdraw_calibration(
    State(state): State<AppState>,
    Extension(Actor(actor)): Extension<Actor>,
    id: Result<Path<CalibrationId>, PathRejection>,
) -> Api<Value> {
    let id = id?.0;
    Ok(Json(json!(to_completion(async move { state.gateway.withdraw_calibration(&id, &actor).await }).await?)))
}

#[cfg(feature = "demo")]
async fn demo_upstream(State(state): State<AppState>) -> Api<Value> {
    let control = state.demo_upstream.ok_or_else(|| ApiError::not_found("the mock upstream is only available in demo mode"))?;
    Ok(Json(json!({ "fault": control.fault(), "requests": control.requests() })))
}

#[cfg(feature = "demo")]
#[derive(Deserialize)]
struct DemoUpstreamBody {
    fault: crate::upstream::mock::Fault,
}

/// Breaks or heals the mock upstream, to rehearse failover from the console.
#[cfg(feature = "demo")]
async fn set_demo_upstream(State(state): State<AppState>, body: Result<Json<DemoUpstreamBody>, JsonRejection>) -> Api<Value> {
    let control = state.demo_upstream.ok_or_else(|| ApiError::not_found("the mock upstream is only available in demo mode"))?;
    control.set_fault(body?.0.fault);
    // Poll at once so the console shows the new state without waiting for the next tick.
    state.gateway.refresh_all().await;
    Ok(Json(json!({ "fault": control.fault(), "requests": control.requests() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_map_to_their_operator_and_nothing_else() {
        let auth = AdminAuth::new(&[("mika".to_owned(), Secret::new("token-for-mika-0001")), ("ken".to_owned(), Secret::new("token-for-ken-00002"))]);
        assert_eq!(auth.operator("token-for-mika-0001"), Some("mika"));
        assert_eq!(auth.operator("token-for-ken-00002"), Some("ken"));
        for wrong in ["", "token-for-mika-000", "token-for-mika-00011", "TOKEN-FOR-MIKA-0001", "mika"] {
            assert_eq!(auth.operator(wrong), None, "{wrong}");
        }
        assert_eq!(AdminAuth::new(&[]).operator(""), None, "no operators means no access, not open access");
    }

    #[test]
    fn a_token_is_matched_whole_at_every_position() {
        const TOKEN: &str = "token-for-mika-0001";
        // Two operators share a token prefix, and one token is shared outright.
        let auth = AdminAuth::new(&[
            ("mika".to_owned(), Secret::new(TOKEN)),
            ("ken".to_owned(), Secret::new("token-for-mika-0002")),
            ("aya".to_owned(), Secret::new("shared-token-0000001")),
            ("ren".to_owned(), Secret::new("shared-token-0000001")),
        ]);
        assert_eq!(auth.operator(TOKEN), Some("mika"));
        assert_eq!(auth.operator("token-for-mika-0002"), Some("ken"));
        assert_eq!(auth.operator("shared-token-0000001"), Some("ren"), "every operator is compared; the last match wins");
        // Flipping any single byte, wherever it is, is a different token.
        for index in 0..TOKEN.len() {
            let mut guess = TOKEN.as_bytes().to_vec();
            guess[index] ^= 0x01;
            assert_eq!(auth.operator(std::str::from_utf8(&guess).unwrap()), None, "byte {index}");
        }
    }
}
