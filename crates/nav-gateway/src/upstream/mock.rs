//! An in-process stand-in for the `v0200` upstream, speaking its wire format
//! over real HTTP.
//!
//! The demo server and the integration suites point [`V0200Provider`] at
//! this, so the form-encoded request path, the credential check and the
//! failure modes are exercised end to end with no external service. All of
//! its data is synthetic.
//!
//! [`V0200Provider`]: super::v0200::V0200Provider

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Form, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::L10n;

/// What the mock does to the next request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    None,
    /// Answers `503` at once.
    Unavailable,
    /// Accepts the request and never answers.
    Hang,
}

/// One store or facility as the upstream holds it.
#[derive(Debug, Clone, Default)]
pub struct MockEntity {
    pub id: String,
    pub name: L10n,
    /// `v0200` facility category; empty for a store.
    pub category: String,
    /// Store category flags that are set (`category_restaurant`, …).
    pub store_flags: Vec<&'static str>,
    pub floor: String,
    /// The `point` member exactly as it goes on the wire.
    pub point: Value,
    pub rflag: Option<i32>,
    pub area: Option<L10n>,
    /// `(day label, open, close)` per window.
    pub hours: Vec<(L10n, String, String)>,
    pub website: Option<String>,
    pub deleted: bool,
    /// `[lon, lat]` of an outside-station record.
    pub external: Option<[f64; 2]>,
}

#[derive(Debug, Clone)]
pub struct MockOperation {
    pub line_code: String,
    pub line_name: L10n,
    pub status: L10n,
    pub message: L10n,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct MockStation {
    pub facilities: Vec<MockEntity>,
    pub stores: Vec<MockEntity>,
    pub operations: Vec<MockOperation>,
}

pub struct MockControl {
    api_user_id: String,
    stations: HashMap<String, MockStation>,
    fault: AtomicU8,
    requests: AtomicU64,
}

impl MockControl {
    pub fn new(api_user_id: impl Into<String>, stations: HashMap<String, MockStation>) -> Self {
        Self { api_user_id: api_user_id.into(), stations, fault: AtomicU8::new(0), requests: AtomicU64::new(0) }
    }

    pub fn fault(&self) -> Fault {
        match self.fault.load(Ordering::SeqCst) {
            1 => Fault::Unavailable,
            2 => Fault::Hang,
            _ => Fault::None,
        }
    }

    pub fn set_fault(&self, fault: Fault) {
        self.fault.store(fault as u8, Ordering::SeqCst);
    }

    /// Requests received so far, failed ones included.
    pub fn requests(&self) -> u64 {
        self.requests.load(Ordering::SeqCst)
    }
}

type Params = HashMap<String, String>;

fn pick<'a>(name: &'a L10n, params: &Params) -> &'a str {
    if params.get("language").map(String::as_str) == Some("en") {
        &name.en
    } else {
        &name.ja
    }
}

/// Fields every list item carries, with the string/number mix of the real feed.
fn common(entity: &MockEntity, index: usize, params: &Params) -> Value {
    let mut item = json!({
        "symbol_id": entity.id,
        "name": pick(&entity.name, params),
        "floor": entity.floor,
        "floor_detail": "",
        "point": entity.point,
        "marker": "marker_default",
        "nodeid1": if index % 2 == 0 { json!(index) } else { json!(index.to_string()) },
        "is_map_link": if entity.external.is_some() { "t" } else { "f" },
        // Numbers and numeric strings, as the contract warns.
        "rflag": match entity.rflag {
            Some(flag) if index % 2 == 0 => json!(flag),
            Some(flag) => json!(flag.to_string()),
            None => Value::Null,
        },
    });
    if let Some([lon, lat]) = entity.external {
        item["longitude"] = json!(lon.to_string());
        item["latitude"] = json!(lat);
    }
    item
}

/// Runs the checks common to every endpoint, then `respond`.
async fn endpoint(control: &MockControl, station: &str, params: &Params, respond: impl FnOnce(&MockStation) -> Value) -> Response {
    control.requests.fetch_add(1, Ordering::SeqCst);
    let caller = params.get("id").map(String::as_str).unwrap_or_default();
    match control.fault() {
        // A realistic error page: it echoes the caller id. The gateway must not pass it on.
        Fault::Unavailable => return (StatusCode::SERVICE_UNAVAILABLE, format!("<html>Service Unavailable for caller {caller}</html>")).into_response(),
        Fault::Hang => tokio::time::sleep(Duration::from_secs(3_600)).await,
        Fault::None => {}
    }
    if caller != control.api_user_id || params.get("api_version").map(String::as_str) != Some("00001") {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": format!("unknown caller {caller}") }))).into_response();
    }
    if !matches!(params.get("language").map(String::as_str), Some("ja" | "en")) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "language" }))).into_response();
    }
    match control.stations.get(station) {
        Some(data) => Json(respond(data)).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn facility_list(State(control): State<Arc<MockControl>>, Path(station): Path<String>, Form(params): Form<Params>) -> Response {
    endpoint(&control, &station, &params, |data| {
        let category = params.get("category").cloned().unwrap_or_default();
        let list: Vec<Value> = data
            .facilities
            .iter()
            .enumerate()
            .filter(|(_, e)| e.category == category)
            .map(|(index, e)| {
                let mut item = common(e, index, &params);
                item["kind"] = json!(e.category);
                item["pict"] = json!(format!("pict_{}", e.category));
                item
            })
            .collect();
        json!({ "list": list })
    })
    .await
}

async fn store_list(State(control): State<Arc<MockControl>>, Path(station): Path<String>, Form(params): Form<Params>) -> Response {
    endpoint(&control, &station, &params, |data| {
        let list: Vec<Value> = data
            .stores
            .iter()
            .enumerate()
            .map(|(index, e)| {
                let mut item = common(e, index, &params);
                for flag in ["category_restaurant", "category_bento", "category_souvenir", "category_shopping", "category_service"] {
                    item[flag] = json!(if e.store_flags.contains(&flag) { "1" } else { "0" });
                }
                item["area_name"] = json!(e.area.as_ref().map(|a| pick(a, &params)).unwrap_or_default());
                item["is_show_detail"] = json!(if index % 2 == 0 { "true" } else { "1" });
                item["store_hp_for_list"] = json!(e.website.clone().unwrap_or_default());
                item["photo_pict"] = json!("");
                item
            })
            .collect();
        json!({ "list": list })
    })
    .await
}

async fn detail(State(control): State<Arc<MockControl>>, Path(station): Path<String>, Form(params): Form<Params>) -> Response {
    endpoint(&control, &station, &params, |data| {
        let wanted = params.get("param").cloned().unwrap_or_default();
        let pool = if params.get("detailType").map(String::as_str) == Some("store") { &data.stores } else { &data.facilities };
        let items: Vec<Value> = pool
            .iter()
            .filter(|e| e.id == wanted)
            .map(|e| {
                let mut item = json!({ "symbol_id": e.id, "name": pick(&e.name, &params), "description": "", "delete_flg": if e.deleted { "1" } else { "0" }, "link_hp": e.website.clone().unwrap_or_default(), "floor": e.floor, "point": e.point });
                for n in 1..=3 {
                    let (week, open, close) = e.hours.get(n - 1).map(|(week, open, close)| (pick(week, &params), open.as_str(), close.as_str())).unwrap_or_default();
                    item[format!("time_week{n}")] = json!(week);
                    item[format!("time_open{n}")] = json!(open);
                    item[format!("time_close{n}")] = json!(close);
                }
                item
            })
            .collect();
        json!({ "detailData": items })
    })
    .await
}

async fn operation_info(State(control): State<Arc<MockControl>>, Path(station): Path<String>, Form(params): Form<Params>) -> Response {
    endpoint(&control, &station, &params, |data| {
        let items: Vec<Value> = data
            .operations
            .iter()
            .map(|op| json!({ "lin_cd": op.line_code, "lin_nm": pick(&op.line_name, &params), "ope_icn": "", "ope_num": "0", "ope_nm": pick(&op.status, &params), "txt": pick(&op.message, &params), "dt": op.updated_at }))
            .collect();
        json!({ "operationInfo": items })
    })
    .await
}

/// The mock as a router: each station's API lives under `/{station}/…`,
/// which is that station's `baseUrl`.
pub fn router(control: Arc<MockControl>) -> Router {
    Router::new()
        .route("/{station}/FacilityList/getFacilityList", post(facility_list))
        .route("/{station}/FacilityList/getStoreList", post(store_list))
        .route("/{station}/FacilityList/getDetail", post(detail))
        .route("/{station}/OperationInfo/getOperationInfoList", post(operation_info))
        .with_state(control)
}

/// Serves the mock on an ephemeral loopback port until the runtime shuts down.
pub async fn spawn(control: Arc<MockControl>) -> std::io::Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router(control)).await {
            tracing::error!(%error, "mock upstream stopped");
        }
    });
    Ok(address)
}
